use crate::config::{self, Config};
use crate::discord;
use crate::game;
use crate::icon;
use crate::mux;
use crate::audio;
use crate::sound;
use crate::thumb;
use crate::trim;
use crate::update;
use base64::Engine;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::num::NonZeroIsize;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, ILFree, IShellItem, SHCreateItemFromParsingName,
    SHOpenFolderAndSelectItems, SHParseDisplayName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{Rect, WebView, WebViewBuilder};

const ICON_COPY: &str = "<span class=\"swap\"><svg class=\"copy-icon\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><rect x=\"9\" y=\"9\" width=\"13\" height=\"13\" rx=\"2\"></rect><path d=\"M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1\"></path></svg><progress class=\"loading-spinner spin\" aria-hidden=\"true\"></progress><svg class=\"check\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M20 6 9 17l-5-5\"></path></svg></span>";
const ICON_EYE: &str = "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z\"></path><circle cx=\"12\" cy=\"12\" r=\"3\"></circle></svg>";
const ICON_TRASH: &str = "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M3 6h18\"></path><path d=\"M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2\"></path><path d=\"M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6\"></path><path d=\"M10 11v6\"></path><path d=\"M14 11v6\"></path></svg>";
const ICON_FOLDER: &str = "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z\"></path></svg>";
const WM_IPC: u32 = WM_APP + 10;
const WM_REFRESH: u32 = WM_APP + 11;
const WM_COPIED: u32 = WM_APP + 12;
const WM_CLIPS: u32 = WM_APP + 13;
const WM_COPY_FAILED: u32 = WM_APP + 14;
const WM_UPDATE: u32 = WM_APP + 15;
const WM_TRIM: u32 = WM_APP + 16;
const WM_MIC: u32 = WM_APP + 17;
const WIDTH: i32 = 920;
const HEIGHT: i32 = 640;

static OPEN: Mutex<Option<isize>> = Mutex::new(None);
static ON_SAVE: Mutex<Option<fn(Config)>> = Mutex::new(None);
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static COPY_OK: Mutex<Vec<String>> = Mutex::new(Vec::new());
static COPY_ERR: Mutex<Vec<String>> = Mutex::new(Vec::new());
static COPYING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static UPDATE_JSON: Mutex<Option<String>> = Mutex::new(None);
static UPDATE_BUSY: Mutex<bool> = Mutex::new(false);
static TRIM_JSON: Mutex<Option<String>> = Mutex::new(None);
static TRIM_BUSY: Mutex<bool> = Mutex::new(false);
static MIC_JSON: Mutex<Option<String>> = Mutex::new(None);
static MIC_BUSY: Mutex<bool> = Mutex::new(false);

thread_local! {
    static VIEW: RefCell<Option<WebView>> = const { RefCell::new(None) };
    static DRAFT: RefCell<Option<Config>> = const { RefCell::new(None) };
}

struct Parent(isize);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, raw_window_handle::HandleError> {
        let hwnd = NonZeroIsize::new(self.0).ok_or(raw_window_handle::HandleError::Unavailable)?;
        let handle = Win32WindowHandle::new(hwnd);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

pub fn refresh_clips() {
    if let Some(hwnd) = *OPEN.lock().unwrap() {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLIPS, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn open(config: Config, on_save: fn(Config)) {
    *ON_SAVE.lock().unwrap() = Some(on_save);
    if let Some(hwnd) = *OPEN.lock().unwrap() {
        unsafe {
            let hwnd = HWND(hwnd as *mut _);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            let _ = PostMessageW(Some(hwnd), WM_REFRESH, WPARAM(0), LPARAM(0));
        }
        return;
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let _ = run(config);
        *OPEN.lock().unwrap() = None;
        VIEW.with(|view| *view.borrow_mut() = None);
        DRAFT.with(|draft| *draft.borrow_mut() = None);
    });
}

fn run(config: Config) -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message().to_string())?;
        let instance = instance.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hIcon: icon::load_big(instance),
            lpszClassName: w!("RaiderClipsSettings"),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.message().to_string())?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE | WS_THICKFRAME | WS_MAXIMIZEBOX;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        let _ = AdjustWindowRect(&mut frame, style, false);
        let win_w = frame.right - frame.left;
        let win_h = frame.bottom - frame.top;
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class.lpszClassName,
            w!("RaiderClips"),
            style,
            (screen_w - win_w) / 2,
            (screen_h - win_h) / 2,
            win_w,
            win_h,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| e.message().to_string())?;
        icon::apply_window(hwnd, instance);
        *OPEN.lock().unwrap() = Some(hwnd.0 as isize);
        let html = page_html(&config);
        DRAFT.with(|draft| *draft.borrow_mut() = Some(config));
        let hwnd_bits = hwnd.0 as isize;
        let webview = WebViewBuilder::new()
            .with_html(html)
            .with_devtools(false)
            .with_hotkeys_zoom(false)
            .with_background_color((255, 255, 255, 255))
            .with_asynchronous_custom_protocol("clipthumb".into(), |_id, request, responder| {
                std::thread::spawn(move || responder.respond(media_response(&request)));
            })
            .with_ipc_handler(move |request| {
                PENDING.lock().unwrap().push(request.body().clone());
                let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_IPC, WPARAM(0), LPARAM(0));
            })
            .build_as_child(&Parent(hwnd.0 as isize))
            .map_err(|e| e.to_string())?;
        fit_webview(&webview, hwnd);
        VIEW.with(|view| *view.borrow_mut() = Some(webview));
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

fn page_html(config: &Config) -> String {
    let font = base64::engine::general_purpose::STANDARD.encode(include_bytes!("../assets/geist-latin.woff2"));
    let icon = base64::engine::general_purpose::STANDARD.encode(include_bytes!("../assets/icon.png"));
    include_str!("../assets/ui.html")
        .replace("{{GEIST}}", &font)
        .replace("{{ICON}}", &icon)
        .replace("{{STATE}}", &state_json(config))
        .replace("{{CLIPS}}", &clips_html(config))
}

fn clips_html(config: &Config) -> String {
    let clips = mux::list_clips(&config.output);
    if clips.is_empty() {
        return "<p class=\"empty\">Todavía no hay clips.</p>".into();
    }
    clips
        .into_iter()
        .map(|path| {
            let raw_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = html_escape(&raw_name);
            let full = html_escape(&path.to_string_lossy());
            let game_name = html_escape(&game::clip_game(&path, &config.output));
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) as f64 / 1_000_000.0;
            let src = html_escape(&thumb_src(&path));
            let copy_label = html_escape(&format!("Copiar {raw_name}"));
            let view_label = html_escape(&format!("Ver {raw_name}"));
            let reveal_label = html_escape(&format!("Mostrar {raw_name} en el Explorador"));
            let delete_label = html_escape(&format!("Borrar {raw_name}"));
            format!(
                "<article class=\"clip\" data-game=\"{game_name}\"><img src=\"{src}\" alt=\"\" width=\"240\" height=\"135\"><button type=\"button\" class=\"icon-btn copy\" data-cmd=\"discord\" data-path=\"{full}\" aria-label=\"{copy_label}\">{ICON_COPY}</button><h3>{name}</h3><p>{game_name} · {size:.1} MB</p><footer class=\"clip-actions\"><button type=\"button\" class=\"icon-btn\" data-cmd=\"open\" data-path=\"{full}\" aria-label=\"{view_label}\">{ICON_EYE}</button><button type=\"button\" class=\"icon-btn\" data-cmd=\"reveal\" data-path=\"{full}\" aria-label=\"{reveal_label}\">{ICON_FOLDER}</button><button type=\"button\" class=\"icon-btn danger\" data-cmd=\"delete\" data-path=\"{full}\" aria-label=\"{delete_label}\">{ICON_TRASH}</button></footer></article>"
            )
        })
        .collect()
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn thumb_src(path: &std::path::Path) -> String {
    format!(
        "http://clipthumb.localhost/thumb?path={}",
        url_encode(&path.to_string_lossy())
    )
}

fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn url_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn query_param(uri: &str, key: &str) -> Option<String> {
    let query = uri.split_once('?')?.1;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=')?;
        if name == key {
            return url_decode(value);
        }
    }
    None
}

fn allowed_clip(path: &std::path::Path) -> bool {
    let Ok(config) = config::load() else { return false };
    let Ok(folder) = config.output.canonicalize() else { return false };
    let Ok(file) = path.canonicalize() else { return false };
    file.starts_with(&folder)
        && file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
}

fn media_response(request: &wry::http::Request<Vec<u8>>) -> wry::http::Response<Vec<u8>> {
    let uri = request.uri().to_string();
    if uri.contains("/video?") {
        return video_response(request);
    }
    thumb_response(request)
}

fn video_response(request: &wry::http::Request<Vec<u8>>) -> wry::http::Response<Vec<u8>> {
    let uri = request.uri().to_string();
    let Some(raw) = query_param(&uri, "path") else {
        return empty_thumb(400);
    };
    let path = PathBuf::from(raw);
    if !allowed_clip(&path) {
        return empty_thumb(403);
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return empty_thumb(404);
    };
    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return empty_thumb(500);
    };
    if file.seek(SeekFrom::Start(0)).is_err() {
        return empty_thumb(500);
    }
    const MAX_LEN: u64 = 2 * 1024 * 1024;
    if let Some(range) = request.headers().get("range").and_then(|value| value.to_str().ok()) {
        let Some((start, mut end)) = parse_range(range, len) else {
            return wry::http::Response::builder()
                .status(416)
                .header("Content-Range", format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap();
        };
        end = start + (end - start).min(len - start).min(MAX_LEN - 1);
        let bytes_to_read = (end + 1 - start) as usize;
        let mut buf = vec![0u8; bytes_to_read];
        if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut buf).is_err() {
            return empty_thumb(500);
        }
        return wry::http::Response::builder()
            .status(206)
            .header("Content-Type", "video/mp4")
            .header("Accept-Ranges", "bytes")
            .header("Content-Range", format!("bytes {start}-{end}/{len}"))
            .header("Content-Length", bytes_to_read.to_string())
            .header("Cache-Control", "no-store")
            .body(buf)
            .unwrap();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return empty_thumb(500);
    }
    wry::http::Response::builder()
        .header("Content-Type", "video/mp4")
        .header("Accept-Ranges", "bytes")
        .header("Content-Length", len.to_string())
        .header("Cache-Control", "no-store")
        .body(buf)
        .unwrap()
}

fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    if let Some(suffix) = spec.strip_prefix('-') {
        let take = suffix.parse::<u64>().ok()?.min(len);
        return Some((len - take, len - 1));
    }
    let (start_text, end_text) = spec.split_once('-')?;
    let start = start_text.parse::<u64>().ok()?;
    if start >= len {
        return None;
    }
    let end = if end_text.is_empty() {
        len - 1
    } else {
        end_text.parse::<u64>().ok()?.min(len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn thumb_response(request: &wry::http::Request<Vec<u8>>) -> wry::http::Response<Vec<u8>> {
    let uri = request.uri().to_string();
    if uri.contains("/icon?") {
        let Some(game_name) = query_param(&uri, "game") else {
            return empty_thumb(400);
        };
        let Some(exe) = game::exe_for(&game_name) else {
            return empty_thumb(404);
        };
        return image_thumb(thumb::icon_bytes(&exe));
    }
    let Some(raw) = query_param(&uri, "path") else {
        return empty_thumb(400);
    };
    let path = PathBuf::from(raw);
    if !allowed_clip(&path) {
        return empty_thumb(403);
    }
    image_thumb(thumb::bmp_bytes(&path))
}

fn image_thumb(bytes: Option<Vec<u8>>) -> wry::http::Response<Vec<u8>> {
    match bytes {
        Some(bytes) => wry::http::Response::builder()
            .header(wry::http::header::CONTENT_TYPE, "image/bmp")
            .header(wry::http::header::CACHE_CONTROL, "no-store")
            .body(bytes)
            .unwrap(),
        None => empty_thumb(404),
    }
}

fn empty_thumb(status: u16) -> wry::http::Response<Vec<u8>> {
    wry::http::Response::builder()
        .status(status)
        .body(Vec::new())
        .unwrap()
}

fn fit_webview(webview: &WebView, hwnd: HWND) {
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let _ = webview.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(client.right.max(1) as u32, client.bottom.max(1) as u32).into(),
        });
    }
}

fn clips_json(output: &std::path::Path) -> String {
    let clips: Vec<Value> = mux::list_clips(output)
        .into_iter()
        .map(|path| {
            let game_name = game::clip_game(&path, output);
            let mut clip = json!({
                "path": path.to_string_lossy(),
                "name": path.file_name().unwrap_or_default().to_string_lossy(),
                "size": std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                "game": game_name,
            });
            if game::exe_for(&game_name).is_some() {
                clip["icon"] = json!(format!(
                    "http://clipthumb.localhost/icon?game={}",
                    url_encode(&game_name)
                ));
            }
            clip
        })
        .collect();
    serde_json::to_string(&clips).unwrap_or_else(|_| "[]".into())
}

fn state_json(config: &Config) -> String {
    json!({
        "replay_seconds": config.replay_seconds,
        "fps": config.fps,
        "bitrate_mbps": config.bitrate_mbps,
        "mic": config.mic,
        "mic_volume": config.mic_volume,
        "save_key": config.save_key.text,
        "record_key": config.record_key.text,
        "discord_key": config.discord_key.text,
        "toggle_key": config.toggle_key.text,
        "start_with_windows": config.start_with_windows,
        "beep_volume": config.beep_volume,
        "version": update::VERSION,
        "output": config.output.to_string_lossy(),
        "clips": serde_json::from_str::<Value>(&clips_json(&config.output)).unwrap_or_else(|_| json!([])),
    })
    .to_string()
}

fn push_state() {
    let Some(config) = DRAFT.with(|draft| draft.borrow().clone()) else { return };
    eval(&format!("window.clipApply({})", state_json(&config)));
}

fn eval(script: &str) {
    VIEW.with(|view| {
        if let Some(webview) = view.borrow().as_ref() {
            let _ = webview.evaluate_script(script);
        }
    });
}

fn handle_ipc(hwnd: HWND, body: &str) {
    let Ok(value) = serde_json::from_str::<Value>(body) else { return };
    let cmd = value.get("cmd").and_then(Value::as_str).unwrap_or("");
    match cmd {
        "ready" => push_state(),
        "refresh" => {
            let output = DRAFT.with(|draft| draft.borrow().as_ref().map(|config| config.output.clone()));
            if let Some(output) = output {
                let _ = std::fs::create_dir_all(&output);
                eval(&format!("window.clipClips({})", clips_json(&output)));
            }
        }
        "save" => {
            if let Some(config) = config_from_json(value.get("config")) {
                if let Err(e) = config::save(&config) {
                    crate::log::write(&e);
                    return;
                }
                DRAFT.with(|draft| *draft.borrow_mut() = Some(config.clone()));
                if let Some(cb) = *ON_SAVE.lock().unwrap() {
                    cb(config);
                }
                eval("window.clipSaved()");
            }
        }
        "close" => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        "open" => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                open_path(path);
            }
        }
        "trim" => start_trim(hwnd, &value),
        "reveal" => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                reveal_path(path);
            }
        }
        "discord" => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                let path_text = path.to_string();
                {
                    let mut copying = COPYING.lock().unwrap();
                    if copying.iter().any(|item| item == &path_text) {
                        return;
                    }
                    copying.push(path_text.clone());
                }
                let path = PathBuf::from(path);
                let hwnd_bits = hwnd.0 as isize;
                std::thread::spawn(move || {
                    let result = discord::copy_clip(&path);
                    COPYING.lock().unwrap().retain(|item| item != &path_text);
                    match result {
                        Ok(_) => {
                            COPY_OK.lock().unwrap().push(path_text);
                            unsafe {
                                let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_COPIED, WPARAM(0), LPARAM(0));
                            }
                        }
                        Err(e) => {
                            crate::log::write(&e);
                            COPY_ERR.lock().unwrap().push(path_text);
                            unsafe {
                                let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_COPY_FAILED, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                });
            }
        }
        "delete" => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                let path = PathBuf::from(path);
                let _ = std::fs::remove_file(&path);
                let sidecar = path.with_file_name(format!(
                    "{} Discord.mp4",
                    path.file_stem().unwrap_or_default().to_string_lossy()
                ));
                let _ = std::fs::remove_file(sidecar);
                if let Some(output) = DRAFT.with(|draft| draft.borrow().as_ref().map(|config| config.output.clone())) {
                    eval(&format!("window.clipClips({})", clips_json(&output)));
                }
            }
        }
        "folder" => {
            let current = value
                .get("output")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .or_else(|| DRAFT.with(|draft| draft.borrow().as_ref().map(|c| c.output.clone())))
                .unwrap_or_else(|| config::data_dir().join("Clips"));
            if let Some(folder) = pick_folder(&current) {
                DRAFT.with(|draft| {
                    if let Some(config) = draft.borrow_mut().as_mut() {
                        config.output = folder.clone();
                    }
                });
                eval(&format!(
                    "window.clipFolder({})",
                    serde_json::to_string(&folder.to_string_lossy()).unwrap_or_else(|_| "\"\"".into())
                ));
            }
        }
        "beep" => {
            let volume = value.get("volume").and_then(Value::as_u64).unwrap_or(25) as u32;
            sound::play(volume.min(100));
        }
        "mic_test" => {
            let volume = value.get("volume").and_then(Value::as_u64).unwrap_or(100) as u32;
            start_mic_test(hwnd, volume.min(100));
        }
        "check_update" => start_update(hwnd, false),
        "install_update" => start_update(hwnd, true),
        "hotkey" => {
            let slot = value.get("slot").and_then(Value::as_str).unwrap_or("");
            let mut modifiers = 0;
            if value.get("ctrl").and_then(Value::as_bool) == Some(true) {
                modifiers |= 2;
            }
            if value.get("alt").and_then(Value::as_bool) == Some(true) {
                modifiers |= 1;
            }
            if value.get("shift").and_then(Value::as_bool) == Some(true) {
                modifiers |= 4;
            }
            let vk = value.get("vk").and_then(Value::as_u64).unwrap_or(0) as u32;
            match config::hotkey_from(modifiers, vk) {
                Ok(hotkey) => {
                    let text = hotkey.text.clone();
                    DRAFT.with(|draft| {
                        if let Some(config) = draft.borrow_mut().as_mut() {
                            match slot {
                                "save" => config.save_key = hotkey,
                                "record" => config.record_key = hotkey,
                                "discord" => config.discord_key = hotkey,
                                "toggle" => config.toggle_key = hotkey,
                                _ => {}
                            }
                        }
                    });
                    eval(&format!(
                        "window.clipHotkey({}, {})",
                        serde_json::to_string(slot).unwrap_or_else(|_| "\"\"".into()),
                        serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".into())
                    ));
                }
                Err(e) => crate::log::write(&e),
            }
        }
        _ => {}
    }
}

fn config_from_json(value: Option<&Value>) -> Option<Config> {
    let value = value?;
    let mut config = DRAFT.with(|draft| draft.borrow().clone())?;
    config.replay_seconds = value.get("replay_seconds")?.as_u64()? as u32;
    config.fps = value.get("fps")?.as_u64()? as u32;
    config.bitrate_mbps = value.get("bitrate_mbps")?.as_u64()? as u32;
    config.mic = value.get("mic")?.as_bool()?;
    config.mic_volume = value.get("mic_volume")?.as_u64()? as u32;
    config.start_with_windows = value.get("start_with_windows")?.as_bool()?;
    config.beep_volume = value.get("beep_volume")?.as_u64()? as u32;
    if let Some(output) = value.get("output").and_then(Value::as_str) {
        config.output = PathBuf::from(output);
    }
    if !(5..=1200).contains(&config.replay_seconds)
        || !(15..=144).contains(&config.fps)
        || !(2..=80).contains(&config.bitrate_mbps)
        || config.beep_volume > 100
        || config.mic_volume > 100
    {
        crate::log::write("Hay un valor fuera de rango.");
        return None;
    }
    Some(config)
}

fn start_mic_test(hwnd: HWND, volume: u32) {
    {
        let mut busy = MIC_BUSY.lock().unwrap();
        if *busy {
            return;
        }
        *busy = true;
    }
    let hwnd_bits = hwnd.0 as isize;
    std::thread::spawn(move || {
        let payload = match audio::preview(volume) {
            Ok((wav, heard)) => {
                sound::play_wav(&wav);
                serde_json::json!({
                    "ok": true,
                    "heard": heard,
                    "message": if heard {
                        "Prueba de micrófono lista."
                    } else {
                        "No se detectó señal del micrófono."
                    },
                })
            }
            Err(e) => {
                crate::log::write(&format!("Micrófono: {e}"));
                serde_json::json!({
                    "ok": false,
                    "heard": false,
                    "message": "No se pudo usar el micrófono.",
                })
            }
        };
        *MIC_JSON.lock().unwrap() = Some(payload.to_string());
        *MIC_BUSY.lock().unwrap() = false;
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_MIC, WPARAM(0), LPARAM(0));
        }
    });
}

fn start_trim(hwnd: HWND, value: &Value) {
    let Some(path) = value.get("path").and_then(Value::as_str) else { return };
    let start = value.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = value.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let path = PathBuf::from(path);
    if !allowed_clip(&path) {
        return;
    }
    {
        let mut busy = TRIM_BUSY.lock().unwrap();
        if *busy {
            return;
        }
        *busy = true;
    }
    let hwnd_bits = hwnd.0 as isize;
    std::thread::spawn(move || {
        let payload = match trim::replace(&path, start, end) {
            Ok(()) => serde_json::json!({
                "ok": true,
                "path": path.to_string_lossy(),
            }),
            Err(e) => {
                crate::log::write(&format!("Recorte: {e}"));
                serde_json::json!({
                    "ok": false,
                    "path": path.to_string_lossy(),
                    "message": "No se pudo recortar el clip.",
                })
            }
        };
        *TRIM_JSON.lock().unwrap() = Some(payload.to_string());
        *TRIM_BUSY.lock().unwrap() = false;
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_TRIM, WPARAM(0), LPARAM(0));
        }
    });
}

fn start_update(hwnd: HWND, install: bool) {
    {
        let mut busy = UPDATE_BUSY.lock().unwrap();
        if *busy {
            return;
        }
        *busy = true;
    }
    let hwnd_bits = hwnd.0 as isize;
    std::thread::spawn(move || {
        let payload = if install {
            match update::install() {
                Ok(()) => serde_json::json!({
                    "status": "installing",
                    "message": "Se aplicará la actualización y RaiderClips se reiniciará.",
                    "can_install": false,
                }),
                Err(e) => serde_json::json!({
                    "status": "error",
                    "message": e,
                    "can_install": true,
                }),
            }
        } else {
            update::check()
        };
        *UPDATE_JSON.lock().unwrap() = Some(payload.to_string());
        *UPDATE_BUSY.lock().unwrap() = false;
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_bits as *mut _)), WM_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}

fn pick_folder(current: &PathBuf) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let _ = dialog.SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(current.as_path()), None) {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let text = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = text.to_string().ok()?;
        CoTaskMemFree(Some(text.as_ptr() as _));
        Some(PathBuf::from(path))
    }
}

fn open_path(path: &str) {
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(path),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn reveal_path(path: &str) {
    let path = PathBuf::from(path);
    if !allowed_clip(&path) {
        return;
    }
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut pidl, 0, None).is_err() {
            return;
        }
        let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl as *const _));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            VIEW.with(|view| {
                if let Some(webview) = view.borrow().as_ref() {
                    fit_webview(webview, hwnd);
                }
            });
            LRESULT(0)
        }
        WM_IPC => {
            let messages = std::mem::take(&mut *PENDING.lock().unwrap());
            for body in messages {
                handle_ipc(hwnd, &body);
            }
            LRESULT(0)
        }
        WM_REFRESH => {
            if let Ok(config) = config::load() {
                DRAFT.with(|draft| *draft.borrow_mut() = Some(config));
            }
            push_state();
            LRESULT(0)
        }
        WM_CLIPS => {
            let output = DRAFT.with(|draft| draft.borrow().as_ref().map(|config| config.output.clone()));
            if let Some(output) = output {
                eval(&format!("window.clipClips({})", clips_json(&output)));
            }
            LRESULT(0)
        }
        WM_COPIED => {
            let paths = std::mem::take(&mut *COPY_OK.lock().unwrap());
            for path in paths {
                eval(&format!(
                    "window.clipCopied({})",
                    serde_json::to_string(&path).unwrap_or_else(|_| "\"\"".into())
                ));
            }
            LRESULT(0)
        }
        WM_UPDATE => {
            if let Some(payload) = UPDATE_JSON.lock().unwrap().take() {
                eval(&format!("window.clipUpdate({payload})"));
            }
            LRESULT(0)
        }
        WM_MIC => {
            if let Some(payload) = MIC_JSON.lock().unwrap().take() {
                eval(&format!("window.clipMicTest({payload})"));
            }
            LRESULT(0)
        }
        WM_TRIM => {
            if let Some(payload) = TRIM_JSON.lock().unwrap().take() {
                eval(&format!("window.clipTrimmed({payload})"));
            }
            if let Some(output) = DRAFT.with(|draft| draft.borrow().as_ref().map(|config| config.output.clone())) {
                eval(&format!("window.clipClips({})", clips_json(&output)));
            }
            LRESULT(0)
        }
        WM_COPY_FAILED => {
            let paths = std::mem::take(&mut *COPY_ERR.lock().unwrap());
            for path in paths {
                eval(&format!(
                    "window.clipCopyFailed({})",
                    serde_json::to_string(&path).unwrap_or_else(|_| "\"\"".into())
                ));
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
