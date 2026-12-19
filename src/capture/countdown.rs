use crate::capture::screen::enumerate_monitors;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DT_CENTER, DT_NOCLIP, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FONT_QUALITY, InvalidateRect, PAINTSTRUCT, PS_SOLID, RoundRect,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowLongPtrW, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, GWLP_USERDATA, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

struct CountdownState {
    remaining_secs: u32,
}

/// Displays a sleek, non-activating countdown pill so menus, dropdowns, and tooltips stay open
/// until the capture fires. Returns `true` if countdown finished, `false` if cancelled via Esc.
pub fn run_delay_countdown(seconds: u32) -> bool {
    if seconds == 0 {
        return true;
    }

    let monitors = enumerate_monitors();
    let primary = monitors.iter().find(|m| m.is_primary).or(monitors.first());
    let (wx, wy) = if let Some(m) = primary {
        (m.rect.right() - 250, m.rect.y + 24)
    } else {
        (40, 40)
    };

    let width = 224;
    let height = 60;

    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None)
            .map(|m| m.into())
            .unwrap_or_default();
        let class_name: Vec<u16> = "ScreenGrabCountdownPill\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(countdown_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            WS_POPUP,
            wx,
            wy,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        ) else {
            // Fallback sleep if window creation fails
            std::thread::sleep(Duration::from_secs(seconds as u64));
            return true;
        };

        let mut state = Box::new(CountdownState {
            remaining_secs: seconds,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *state as *mut CountdownState as isize);

        // SW_SHOWNOACTIVATE ensures currently open popup menus/tooltips NEVER lose focus!
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(Some(hwnd), None, false);

        let end_time = Instant::now() + Duration::from_secs(seconds as u64);
        let mut cancelled = false;

        loop {
            // Pump messages without blocking
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Allow Escape to cancel delay
            if (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 {
                cancelled = true;
                break;
            }

            let now = Instant::now();
            if now >= end_time {
                break;
            }

            let secs_left = (end_time - now).as_secs() as u32 + 1;
            if secs_left != state.remaining_secs {
                state.remaining_secs = secs_left;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }

            std::thread::sleep(Duration::from_millis(20));
        }

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        // Brief pause so DWM removes the pill completely before BitBlt freezes the desktop
        std::thread::sleep(Duration::from_millis(45));
        !cancelled
    }
}

unsafe extern "system" fn countdown_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut CountdownState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_invalid() {
                    let bg = CreateSolidBrush(COLORREF(0x00_20_1B_17));
                    let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00_0B_BE_FF));
                    let old_b = SelectObject(hdc, bg.into());
                    let old_p = SelectObject(hdc, pen.into());
                    let _ = RoundRect(hdc, 1, 1, 223, 59, 12, 12);
                    let _ = SelectObject(hdc, old_p);
                    let _ = SelectObject(hdc, old_b);
                    let _ = DeleteObject(pen.into());
                    let _ = DeleteObject(bg.into());

                    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
                    let font = CreateFontW(
                        -20,
                        0,
                        0,
                        0,
                        700,
                        0,
                        0,
                        0,
                        FONT_CHARSET(0),
                        FONT_OUTPUT_PRECISION(0),
                        FONT_CLIP_PRECISION(0),
                        FONT_QUALITY(5),
                        0,
                        PCWSTR(face.as_ptr()),
                    );
                    let old_f = SelectObject(hdc, font.into());
                    let _ = SetBkMode(hdc, TRANSPARENT);
                    let _ = SetTextColor(hdc, COLORREF(0x00_0B_BE_FF));

                    let text = format!("Capturing in {}s…  (Esc)", state.remaining_secs);
                    let mut wide: Vec<u16> = text.encode_utf16().collect();
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 224,
                        bottom: 60,
                    };
                    let _ = DrawTextW(
                        hdc,
                        &mut wide,
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
                    );
                    let _ = SelectObject(hdc, old_f);
                    let _ = DeleteObject(font.into());
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
