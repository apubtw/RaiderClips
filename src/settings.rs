use crate::config::{self, Config};
use crate::discord;
use crate::mux;
use crate::thumb;
use base64::Engine;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::sync::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{Rect, WebView, WebViewBuilder};

const WM_IPC: u32 = WM_APP + 10;
const WM_REFRESH: u32 = WM_APP + 11;
const WIDTH: i32 = 920;
const HEIGHT: i32 = 640;

static OPEN: Mutex<Option<isize>> = Mutex::new(None);
static ON_SAVE: Mutex<Option<fn(Config)>> = Mutex::new(None);
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());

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
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("ClipLocalSettings"),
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
            w!("ClipLocal"),
            style,
            (screen_w - win_w) / 2,
            (screen_h - win_h) / 2,
            win_w,
            win_h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message().to_string())?;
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
                std::thread::spawn(move || responder.respond(thumb_response(&request)));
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
    include_str!("../assets/ui.html")
        .replace("{{GEIST}}", &font)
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
            let name = html_escape(&path.file_name().unwrap_or_default().to_string_lossy());
            let full = html_escape(&path.to_string_lossy());
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) as f64 / 1_000_000.0;
            let src = html_escape(&thumb_src(&path));
            format!(
                "<article class=\"clip\"><img src=\"{src}\" alt=\"\" width=\"480\" height=\"270\"><h3>{name}</h3><p>{size:.1} MB</p><footer class=\"clip-actions\"><button class=\"btn\" data-cmd=\"open\" data-path=\"{full}\">Ver</button><button class=\"btn\" data-cmd=\"discord\" data-path=\"{full}\">Discord</button><button class=\"btn danger\" data-cmd=\"delete\" data-path=\"{full}\">Borrar</button></footer></article>"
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

fn thumb_response(request: &wry::http::Request<Vec<u8>>) -> wry::http::Response<Vec<u8>> {
    let uri = request.uri().to_string();
    let Some(raw) = query_param(&uri, "path") else {
        return wry::http::Response::builder()
            .status(400)
            .body(Vec::new())
            .unwrap();
    };
    let path = PathBuf::from(raw);
    if !allowed_clip(&path) {
        return wry::http::Response::builder()
            .status(403)
            .body(Vec::new())
            .unwrap();
    }
    match thumb::bmp_bytes(&path) {
        Some(bytes) => wry::http::Response::builder()
            .header(wry::http::header::CONTENT_TYPE, "image/bmp")
            .header(wry::http::header::CACHE_CONTROL, "no-store")
            .body(bytes)
            .unwrap(),
        None => wry::http::Response::builder()
            .status(404)
            .body(Vec::new())
            .unwrap(),
    }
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
            json!({
                "path": path.to_string_lossy(),
                "name": path.file_name().unwrap_or_default().to_string_lossy(),
                "size": std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
            })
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
        "save_key": config.save_key.text,
        "record_key": config.record_key.text,
        "discord_key": config.discord_key.text,
        "toggle_key": config.toggle_key.text,
        "start_with_windows": config.start_with_windows,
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
                    crate::toast::show(&e);
                    return;
                }
                DRAFT.with(|draft| *draft.borrow_mut() = Some(config.clone()));
                if let Some(cb) = *ON_SAVE.lock().unwrap() {
                    cb(config);
                }
                crate::toast::show("Ajustes guardados.");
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
        "discord" => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                let path = PathBuf::from(path);
                std::thread::spawn(move || match discord::copy_clip(&path) {
                    Ok(_) => crate::toast::show("Copia lista. Pegar en Discord con Ctrl+V."),
                    Err(e) => crate::toast::show(&e),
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
                Err(e) => crate::toast::show(&e),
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
    config.start_with_windows = value.get("start_with_windows")?.as_bool()?;
    if let Some(output) = value.get("output").and_then(Value::as_str) {
        config.output = PathBuf::from(output);
    }
    if !(5..=1200).contains(&config.replay_seconds)
        || !(15..=144).contains(&config.fps)
        || !(2..=80).contains(&config.bitrate_mbps)
    {
        crate::toast::show("Hay un valor fuera de rango.");
        return None;
    }
    Some(config)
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
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
