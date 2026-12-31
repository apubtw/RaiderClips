#![windows_subsystem = "windows"]

mod audio;
mod buffer;
mod capture;
mod clock;
mod config;
mod discord;
mod encoder;
mod gpu;
mod log;
mod mux;
mod settings;
mod thumb;
mod toast;

use buffer::{Buffer, Shared};
use config::Config;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_OPEN_SETTINGS: u32 = WM_APP + 2;
const SAVE: usize = 1;
const DISCORD: usize = 2;
const TOGGLE: usize = 3;
const FOLDER: usize = 4;
const QUIT: usize = 5;
const RECORD: usize = 6;
const SETTINGS: usize = 7;

struct App {
    hwnd: isize,
    on: bool,
    recording: bool,
    config: Config,
    shared: Shared,
    stop: Arc<AtomicBool>,
}

fn hwnd_of(app: &App) -> HWND {
    HWND(app.hwnd as *mut _)
}

static APP: Mutex<Option<App>> = Mutex::new(None);

fn main() {
    if let Err(e) = start() {
        log::write(&e);
        unsafe {
            MessageBoxW(None, &HSTRING::from(e), w!("ClipLocal"), MB_ICONERROR);
        }
    }
}

fn start() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mutex = CreateMutexW(None, false, w!("ClipLocalSingleInstance")).map_err(|e| e.message().to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(running) = FindWindowW(w!("ClipLocal"), None) {
                let _ = PostMessageW(Some(running), WM_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let _ = mutex;
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.message().to_string())?;
    }

    let config = config::load()?;
    std::fs::create_dir_all(&config.output).map_err(|e| e.to_string())?;
    log::init(config::data_dir().join("log.txt"));
    log::write("ClipLocal iniciado");

    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message().to_string())?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("ClipLocal"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("ClipLocal"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message().to_string())?;

        let shared = Arc::new(Mutex::new(Buffer::new(config.replay_seconds)));
        let stop = Arc::new(AtomicBool::new(false));
        *APP.lock().unwrap() = Some(App {
            hwnd: hwnd.0 as isize,
            on: true,
            recording: false,
            config: config.clone(),
            shared: shared.clone(),
            stop: stop.clone(),
        });
        add_tray(hwnd, true, false);
        register_hotkeys(hwnd, &config);
        start_workers(shared, config, stop.clone());
        toast::show("ClipLocal activo. Clic en el icono para abrir ajustes.");
        settings::open(config::load().unwrap_or_else(|_| config::Config::defaults(&config::data_dir())), apply_config);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(app) = APP.lock().unwrap().as_mut() {
            app.stop.store(true, Ordering::Relaxed);
            app.shared.lock().unwrap().stop_recording();
        }
        remove_tray(hwnd);
        let _ = MFShutdown();
    }
    Ok(())
}

fn start_workers(shared: Shared, config: Config, stop: Arc<AtomicBool>) {
    let video_shared = shared.clone();
    let video_cfg = config.clone();
    let video_stop = stop.clone();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        capture::run(&video_shared, &video_cfg, &video_stop, |e| {
            log::write(&format!("Captura: {e}"));
            toast::show("Hay un problema con la captura de pantalla.");
        });
    });
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        audio::run(&shared, &config, &stop, |e| {
            log::write(&format!("Audio: {e}"));
        });
    });
}

unsafe fn add_tray(hwnd: HWND, on: bool, recording: bool) {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        let tip = if recording {
            "ClipLocal: grabando"
        } else if on {
            "ClipLocal: activo"
        } else {
            "ClipLocal: en pausa"
        };
        for (slot, c) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *slot = c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

unsafe fn remove_tray(hwnd: HWND) {
    unsafe {
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn register_hotkeys(hwnd: HWND, config: &Config) {
    unsafe {
        for id in [SAVE, DISCORD, TOGGLE, RECORD] {
            let _ = UnregisterHotKey(Some(hwnd), id as i32);
        }
        for (id, key) in [
            (SAVE, &config.save_key),
            (RECORD, &config.record_key),
            (DISCORD, &config.discord_key),
            (TOGGLE, &config.toggle_key),
        ] {
            let modifiers = HOT_KEY_MODIFIERS(key.modifiers) | MOD_NOREPEAT;
            if RegisterHotKey(Some(hwnd), id as i32, modifiers, key.vk).is_err() {
                toast::show(&format!("El atajo {} ya está en uso.", key.text));
            }
        }
    }
}

fn save_replay() {
    let (shared, folder) = {
        let app = APP.lock().unwrap();
        let Some(app) = app.as_ref() else { return };
        if !app.on {
            toast::show("ClipLocal está en pausa.");
            return;
        }
        (app.shared.clone(), app.config.output.clone())
    };
    let snapshot = shared.lock().unwrap().snapshot();
    let Some(snapshot) = snapshot else {
        toast::show("Todavía no hay video capturado.");
        return;
    };
    toast::show("Guardando replay...");
    std::thread::spawn(move || match mux::save_replay(&folder, snapshot) {
        Ok(path) => {
            log::write(&format!("Replay guardado: {}", path.display()));
            toast::show("Replay guardado.");
        }
        Err(e) => {
            log::write(&format!("No se pudo guardar: {e}"));
            toast::show("No se pudo guardar el replay.");
        }
    });
}

fn toggle_record() {
    let action = {
        let mut app = APP.lock().unwrap();
        let Some(app) = app.as_mut() else { return };
        if !app.on {
            toast::show("ClipLocal está en pausa.");
            return;
        }
        if app.recording {
            app.recording = false;
            app.shared.lock().unwrap().stop_recording();
            unsafe { add_tray(hwnd_of(app), app.on, false) };
            None
        } else {
            let (tx, rx) = mpsc::channel();
            app.shared.lock().unwrap().start_recording(tx);
            app.recording = true;
            unsafe { add_tray(hwnd_of(app), app.on, true) };
            Some((app.config.output.clone(), rx))
        }
    };
    if let Some((folder, rx)) = action {
        toast::show("Grabación iniciada.");
        std::thread::spawn(move || match mux::record(&folder, rx) {
            Ok(path) => {
                log::write(&format!("Grabación guardada: {}", path.display()));
                toast::show("Grabación guardada.");
            }
            Err(e) => {
                log::write(&format!("Grabación: {e}"));
                toast::show("No se pudo guardar la grabación.");
            }
        });
    } else {
        toast::show("Guardando grabación...");
    }
}

fn copy_discord() {
    let folder = {
        let app = APP.lock().unwrap();
        let Some(app) = app.as_ref() else { return };
        app.config.output.clone()
    };
    toast::show("Preparando copia para Discord...");
    std::thread::spawn(move || match discord::copy_last(&folder) {
        Ok(_) => toast::show("Copia lista. Pegar en Discord con Ctrl+V."),
        Err(e) => {
            log::write(&format!("Discord: {e}"));
            toast::show(&e);
        }
    });
}

fn toggle() {
    let restart = {
        let mut app = APP.lock().unwrap();
        let Some(app) = app.as_mut() else { return };
        if app.recording {
            app.recording = false;
            app.shared.lock().unwrap().stop_recording();
        }
        app.on = !app.on;
        unsafe { add_tray(hwnd_of(app), app.on, false) };
        if app.on {
            app.stop = Arc::new(AtomicBool::new(false));
            Some((app.shared.clone(), app.config.clone(), app.stop.clone()))
        } else {
            app.stop.store(true, Ordering::Relaxed);
            None
        }
    };
    if let Some((shared, config, stop)) = restart {
        start_workers(shared, config, stop);
        toast::show("ClipLocal activo.");
    } else {
        toast::show("ClipLocal en pausa.");
    }
}

fn open_settings() {
    let config = APP
        .lock()
        .unwrap()
        .as_ref()
        .map(|a| a.config.clone())
        .unwrap_or_else(|| config::load().unwrap_or_else(|_| Config::defaults(&config::data_dir())));
    settings::open(config, apply_config);
}

fn apply_config(config: Config) {
    let restart = {
        let mut app = APP.lock().unwrap();
        let Some(app) = app.as_mut() else { return };
        if app.recording {
            app.recording = false;
            app.shared.lock().unwrap().stop_recording();
        }
        app.stop.store(true, Ordering::Relaxed);
        app.config = config.clone();
        app.shared.lock().unwrap().set_keep(config.replay_seconds);
        let _ = std::fs::create_dir_all(&config.output);
        unsafe {
            register_hotkeys(hwnd_of(app), &config);
            add_tray(hwnd_of(app), app.on, false);
        }
        if app.on {
            app.stop = Arc::new(AtomicBool::new(false));
            Some((app.shared.clone(), config, app.stop.clone()))
        } else {
            None
        }
    };
    if let Some((shared, config, stop)) = restart {
        std::thread::sleep(std::time::Duration::from_millis(200));
        start_workers(shared, config, stop);
    }
}

fn open_folder() {
    let folder = APP
        .lock()
        .unwrap()
        .as_ref()
        .map(|a| a.config.output.clone())
        .unwrap_or_else(|| config::data_dir().join("Clips"));
    let _ = std::fs::create_dir_all(&folder);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(folder.as_path()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let (on, recording, save, record, discord, toggle) = APP.lock().unwrap().as_ref().map(|a| {
            (
                a.on,
                a.recording,
                a.config.save_key.text.clone(),
                a.config.record_key.text.clone(),
                a.config.discord_key.text.clone(),
                a.config.toggle_key.text.clone(),
            )
        }).unwrap_or((true, false, "Ctrl+F10".into(), "Ctrl+F9".into(), "Ctrl+F7".into(), "Ctrl+F8".into()));
        let _ = AppendMenuW(menu, MF_STRING, SETTINGS, w!("Ajustes"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let save_label = HSTRING::from(format!("Guardar replay\t{save}"));
        let record_label = HSTRING::from(if recording {
            format!("Detener grabación\t{record}")
        } else {
            format!("Iniciar grabación\t{record}")
        });
        let discord_label = HSTRING::from(format!("Copiar para Discord\t{discord}"));
        let toggle_label = HSTRING::from(if on {
            format!("Pausar captura\t{toggle}")
        } else {
            format!("Reanudar captura\t{toggle}")
        });
        let _ = AppendMenuW(menu, MF_STRING, SAVE, PCWSTR(save_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, RECORD, PCWSTR(record_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, DISCORD, PCWSTR(discord_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, TOGGLE, PCWSTR(toggle_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, FOLDER, w!("Abrir carpeta de clips"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Salir"));
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        command(hwnd, id.0 as usize);
    }
}

fn command(hwnd: HWND, id: usize) {
    match id {
        SAVE => save_replay(),
        RECORD => toggle_record(),
        DISCORD => copy_discord(),
        TOGGLE => toggle(),
        SETTINGS => open_settings(),
        FOLDER => open_folder(),
        QUIT => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            command(hwnd, wparam.0);
            LRESULT(0)
        }
        WM_OPEN_SETTINGS => {
            open_settings();
            LRESULT(0)
        }
        WM_TRAY if lparam.0 as u32 == WM_LBUTTONUP => {
            open_settings();
            LRESULT(0)
        }
        WM_TRAY if lparam.0 as u32 == WM_RBUTTONUP => {
            tray_menu(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
