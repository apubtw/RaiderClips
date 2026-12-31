use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DT_CENTER, DT_VCENTER, DT_WORDBREAK,
    DeleteObject, DrawTextW, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY,
    FillRect, FW_SEMIBOLD, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

pub fn show(text: &str) {
    let text = text.to_string();
    std::thread::spawn(move || {
        let _ = unsafe { popup(&text) };
    });
}

unsafe fn popup(text: &str) -> windows::core::Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: w!("ClipLocalToast"),
            hbrBackground: CreateSolidBrush(COLORREF(0x001C1612)),
            ..Default::default()
        };
        RegisterClassW(&class);
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let width = 380;
        let height = 78;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            &HSTRING::from(text),
            WS_POPUP | WS_VISIBLE,
            screen_w - width - 24,
            screen_h - height - 72,
            width,
            height,
            None,
            None,
            Some(class.hInstance),
            None,
        )?;
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, 16, 16);
        let _ = SetWindowRgn(hwnd, Some(region), true);
        SetWindowTextW(hwnd, &HSTRING::from(text))?;
        let started = std::time::Instant::now();
        let mut msg = MSG::default();
        while started.elapsed().as_millis() < 2400 {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        let _ = DestroyWindow(hwnd);
        Ok(())
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            let brush = CreateSolidBrush(COLORREF(0x001C1612));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
            let accent = CreateSolidBrush(COLORREF(0x002A8A4A));
            FillRect(
                hdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 6,
                    bottom: rect.bottom,
                },
                accent,
            );
            let _ = DeleteObject(accent.into());
            let font = CreateFontW(
                18,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(0),
                0,
                w!("Segoe UI"),
            );
            let old = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00F4F4F4));
            let mut text = [0u16; 256];
            let len = GetWindowTextW(hwnd, &mut text);
            let mut wide: Vec<u16> = text[..len as usize].to_vec();
            let mut text_rect = RECT {
                left: 18,
                top: 8,
                right: rect.right - 12,
                bottom: rect.bottom - 8,
            };
            DrawTextW(hdc, &mut wide, &mut text_rect, DT_CENTER | DT_VCENTER | DT_WORDBREAK);
            SelectObject(hdc, old);
            let _ = DeleteObject(font.into());
            let _ = EndPaint(hwnd, &paint);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
