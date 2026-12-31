use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, SM_CXICON,
    SM_CXSMICON, SendMessageW, WM_SETICON,
};
use windows::core::PCWSTR;

const ICON_ID: PCWSTR = PCWSTR(1usize as *const u16);

pub fn load(instance: HINSTANCE, size: i32) -> HICON {
    unsafe {
        match LoadImageW(Some(instance), ICON_ID, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) {
            Ok(handle) => HICON(handle.0),
            Err(_) => LoadIconW(Some(instance), ICON_ID).unwrap_or_default(),
        }
    }
}

pub fn load_small(instance: HINSTANCE) -> HICON {
    load(instance, unsafe { GetSystemMetrics(SM_CXSMICON) })
}

pub fn load_big(instance: HINSTANCE) -> HICON {
    load(instance, unsafe { GetSystemMetrics(SM_CXICON) })
}

pub fn apply_window(hwnd: HWND, instance: HINSTANCE) {
    unsafe {
        let big = load_big(instance);
        let small = load_small(instance);
        let _ = SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(big.0 as isize)),
        );
        let _ = SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small.0 as isize)),
        );
    }
}
