use crate::model::CaptureMode;
use crossbeam_channel::Sender;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DwmFlush, DwmGetColorizationColor, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, ReleaseDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    VK_SNAPSHOT,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowThreadProcessId, GWLP_USERDATA, HICON, ICONINFO, IDI_APPLICATION,
    IsWindowVisible, LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK,
    WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{BOOL, PCWSTR};

const WM_TRAY_ICON: u32 = WM_APP + 1;

const HOTKEY_ID_PRINT_SCREEN: i32 = 1;
const HOTKEY_ID_CTRL_SHIFT_X: i32 = 2;
const HOTKEY_ID_CTRL_SHIFT_SCROLL: i32 = 3;

const MENU_CAPTURE_ALL: u32 = 1001;
const MENU_CAPTURE_SCROLL: u32 = 1002;
const MENU_CAPTURE_DELAY_3S: u32 = 1003;
const MENU_SHOW_EDITOR: u32 = 1004;
const MENU_QUIT: u32 = 1005;

#[derive(Debug, Clone)]
pub enum PlatformEvent {
    TriggerCapture {
        mode: CaptureMode,
        override_delay: Option<u32>,
    },
    ShowEditor,
    Quit,
}

#[derive(Debug, Clone)]
pub struct HotkeyStatus {
    pub print_screen_active: bool,
    pub ctrl_shift_x_active: bool,
    pub ctrl_shift_scroll_active: bool,
}

struct TrayThreadState {
    tx: Sender<PlatformEvent>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
}

/// Spawns a lightweight hidden Win32 window on a background thread that owns the system tray icon
/// and global hotkeys (`PrintScreen`, `Ctrl+Shift+X`, `Ctrl+Shift+L` for scroll capture).
pub fn spawn_platform_listener(
    use_print_screen: bool,
    tx: Sender<PlatformEvent>,
    repaint_cb: Arc<dyn Fn() + Send + Sync>,
) -> HotkeyStatus {
    let ps_ok = Arc::new(AtomicBool::new(false));
    let csx_ok = Arc::new(AtomicBool::new(false));
    let css_ok = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));

    let ps_ok_c = ps_ok.clone();
    let csx_ok_c = csx_ok.clone();
    let css_ok_c = css_ok.clone();
    let ready_c = ready.clone();

    std::thread::Builder::new()
        .name("screen-grab-tray-hotkeys".to_string())
        .spawn(move || unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)
                .map(|m| m.into())
                .unwrap_or_default();
            let class_name: Vec<u16> = "ScreenGrabTrayHiddenClass\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let Ok(hwnd) = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            ) else {
                ready_c.store(true, Ordering::SeqCst);
                return;
            };

            let mut state = Box::new(TrayThreadState { tx, repaint_cb });
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &mut *state as *mut TrayThreadState as isize,
            );

            // Register global hotkeys
            if use_print_screen {
                let ok = RegisterHotKey(
                    Some(hwnd),
                    HOTKEY_ID_PRINT_SCREEN,
                    HOT_KEY_MODIFIERS(MOD_NOREPEAT.0),
                    VK_SNAPSHOT.0 as u32,
                )
                .is_ok();
                ps_ok_c.store(ok, Ordering::SeqCst);
            }

            // Ctrl+Shift+X -> All-in-One Capture
            let ok_x = RegisterHotKey(
                Some(hwnd),
                HOTKEY_ID_CTRL_SHIFT_X,
                HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
                b'X' as u32,
            )
            .is_ok();
            csx_ok_c.store(ok_x, Ordering::SeqCst);

            // Ctrl+Shift+L -> Scrolling Capture
            let ok_l = RegisterHotKey(
                Some(hwnd),
                HOTKEY_ID_CTRL_SHIFT_SCROLL,
                HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0),
                b'L' as u32,
            )
            .is_ok();
            css_ok_c.store(ok_l, Ordering::SeqCst);

            // Add System Tray Icon (using our custom Fluent viewfinder icon)
            let custom_tray_icon = create_hicon_from_rgba(&build_app_icon_rgba(32), 32, 32);
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = custom_tray_icon
                .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
            let tip = "ScreenGrab — Ctrl+Shift+X to Capture (Right-click for menu)";
            for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
                *dst = src;
            }
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);

            ready_c.store(true, Ordering::SeqCst);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if let Some(hicon) = custom_tray_icon {
                let _ = DestroyIcon(hicon);
            }
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_PRINT_SCREEN);
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_CTRL_SHIFT_X);
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID_CTRL_SHIFT_SCROLL);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        })
        .ok();

    // Wait briefly (up to 300ms) for hotkey registration results
    for _ in 0..30 {
        if ready.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    HotkeyStatus {
        print_screen_active: ps_ok.load(Ordering::SeqCst),
        ctrl_shift_x_active: csx_ok.load(Ordering::SeqCst),
        ctrl_shift_scroll_active: css_ok.load(Ordering::SeqCst),
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayThreadState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &*ptr };

    match msg {
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            match id {
                HOTKEY_ID_PRINT_SCREEN | HOTKEY_ID_CTRL_SHIFT_X => {
                    let _ = state.tx.send(PlatformEvent::TriggerCapture {
                        mode: CaptureMode::AllInOne,
                        override_delay: None,
                    });
                    (state.repaint_cb)();
                }
                HOTKEY_ID_CTRL_SHIFT_SCROLL => {
                    let _ = state.tx.send(PlatformEvent::TriggerCapture {
                        mode: CaptureMode::Scrolling,
                        override_delay: None,
                    });
                    (state.repaint_cb)();
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONDBLCLK {
                let _ = state.tx.send(PlatformEvent::ShowEditor);
                (state.repaint_cb)();
            } else if ev == WM_RBUTTONUP {
                unsafe {
                    show_tray_context_menu(hwnd, state);
                }
            }
            LRESULT(0)
        }

        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe fn show_tray_context_menu(hwnd: HWND, state: &TrayThreadState) {
    unsafe {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };
        let add_item = |id: u32, text: &str| {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(hmenu, MF_STRING, id as usize, PCWSTR(wide.as_ptr()));
        };

        add_item(MENU_CAPTURE_ALL, "Capture (All-in-One)  [Ctrl+Shift+X]");
        add_item(MENU_CAPTURE_SCROLL, "Capture Scrolling Region  [Ctrl+Shift+L]");
        add_item(MENU_CAPTURE_DELAY_3S, "Capture with 3s Delay");
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        add_item(MENU_SHOW_EDITOR, "Open Editor & Library");
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        add_item(MENU_QUIT, "Quit ScreenGrab");

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);

        let cmd = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        )
        .0 as u32;

        let _ = DestroyMenu(hmenu);

        match cmd {
            MENU_CAPTURE_ALL => {
                let _ = state.tx.send(PlatformEvent::TriggerCapture {
                    mode: CaptureMode::AllInOne,
                    override_delay: None,
                });
                (state.repaint_cb)();
            }
            MENU_CAPTURE_SCROLL => {
                let _ = state.tx.send(PlatformEvent::TriggerCapture {
                    mode: CaptureMode::Scrolling,
                    override_delay: None,
                });
                (state.repaint_cb)();
            }
            MENU_CAPTURE_DELAY_3S => {
                let _ = state.tx.send(PlatformEvent::TriggerCapture {
                    mode: CaptureMode::AllInOne,
                    override_delay: Some(3),
                });
                (state.repaint_cb)();
            }
            MENU_SHOW_EDITOR => {
                let _ = state.tx.send(PlatformEvent::ShowEditor);
                (state.repaint_cb)();
            }
            MENU_QUIT => {
                let _ = state.tx.send(PlatformEvent::Quit);
                (state.repaint_cb)();
            }
            _ => {}
        }
    }
}

/// Waits for two DWM composition vblanks so window movement / capture-exclusion changes
/// have finished compositing before capturing the desktop snapshot.
pub fn wait_for_dwm_compose() {
    std::thread::sleep(std::time::Duration::from_millis(55));
    unsafe {
        let _ = DwmFlush();
        let _ = DwmFlush();
    }
}

/// Reads the user's active Windows 11 accent color from DWM (`[r, g, b]`).
pub fn read_windows_accent_color() -> Option<[u8; 3]> {
    unsafe {
        let mut argb: u32 = 0;
        let mut opaque = BOOL(0);
        if DwmGetColorizationColor(&mut argb, &mut opaque).is_ok() {
            let r = ((argb >> 16) & 0xFF) as u8;
            let g = ((argb >> 8) & 0xFF) as u8;
            let b = (argb & 0xFF) as u8;
            if r != 0 || g != 0 || b != 0 {
                return Some([r, g, b]);
            }
        }
        None
    }
}

/// Applies native Windows 11 DWM titlebar colors, rounded corners, and dark/light caption buttons
/// to our visible editor window so the OS chrome blends seamlessly with the Fluent header.
pub fn apply_win11_window_chrome(
    dark: bool,
    caption_rgb: [u8; 3],
    text_rgb: [u8; 3],
    border_rgb: [u8; 3],
) -> bool {
    struct Ctx {
        pid: u32,
        out: Vec<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.pid {
                ctx.out.push(hwnd);
            }
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        pid: std::process::id(),
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    if ctx.out.is_empty() {
        return false;
    }

    let dark_val: i32 = if dark { 1 } else { 0 };
    let caption_cref = COLORREF(
        (caption_rgb[0] as u32) | ((caption_rgb[1] as u32) << 8) | ((caption_rgb[2] as u32) << 16),
    );
    let text_cref = COLORREF(
        (text_rgb[0] as u32) | ((text_rgb[1] as u32) << 8) | ((text_rgb[2] as u32) << 16),
    );
    let border_cref = COLORREF(
        (border_rgb[0] as u32) | ((border_rgb[1] as u32) << 8) | ((border_rgb[2] as u32) << 16),
    );
    let round_pref: u32 = 2; // DWMWCP_ROUND

    for hwnd in ctx.out {
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const i32 as *const _,
                size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &caption_cref as *const COLORREF as *const _,
                size_of::<COLORREF>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                &text_cref as *const COLORREF as *const _,
                size_of::<COLORREF>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_cref as *const COLORREF as *const _,
                size_of::<COLORREF>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round_pref as *const u32 as *const _,
                size_of::<u32>() as u32,
            );
        }
    }
    true
}

/// Procedurally renders a crisp Windows 11 Fluent app icon (rounded accent tile with
/// clean viewfinder corner brackets and aperture dot) as straight RGBA pixels.
pub fn build_app_icon_rgba(size: u32) -> Vec<u8> {
    use tiny_skia::{
        Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
    };

    let Some(mut pixmap) = Pixmap::new(size, size) else {
        return vec![0u8; (size * size * 4) as usize];
    };
    let s = size as f32;

    // Rounded background tile in crisp Windows 11 Fluent Blue
    let pad = s * 0.06;
    let w = s - pad * 2.0;
    let r = s * 0.22;
    let k = 0.552_284_8 * r;
    let mut bg = PathBuilder::new();
    bg.move_to(pad + r, pad);
    bg.line_to(pad + w - r, pad);
    bg.cubic_to(pad + w - r + k, pad, pad + w, pad + r - k, pad + w, pad + r);
    bg.line_to(pad + w, pad + w - r);
    bg.cubic_to(
        pad + w,
        pad + w - r + k,
        pad + w - r + k,
        pad + w,
        pad + w - r,
        pad + w,
    );
    bg.line_to(pad + r, pad + w);
    bg.cubic_to(pad + r - k, pad + w, pad, pad + w - r + k, pad, pad + w - r);
    bg.line_to(pad, pad + r);
    bg.cubic_to(pad, pad + r - k, pad + r - k, pad, pad + r, pad);
    bg.close();

    if let Some(path) = bg.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(Color::from_rgba8(0, 103, 192, 255));
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    // Crisp white viewfinder corner brackets
    let m = s * 0.24;
    let arm = s * 0.16;
    let stroke = Stroke {
        width: (s * 0.085).max(2.0),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let mut white = Paint {
        anti_alias: true,
        ..Default::default()
    };
    white.set_color(Color::WHITE);

    let corners = [
        [(m, m + arm), (m, m), (m + arm, m)],
        [(s - m - arm, m), (s - m, m), (s - m, m + arm)],
        [(s - m, s - m - arm), (s - m, s - m), (s - m - arm, s - m)],
        [(m + arm, s - m), (m, s - m), (m, s - m - arm)],
    ];
    for c in corners {
        let mut pb = PathBuilder::new();
        pb.move_to(c[0].0, c[0].1);
        pb.line_to(c[1].0, c[1].1);
        pb.line_to(c[2].0, c[2].1);
        if let Some(p) = pb.finish() {
            pixmap.stroke_path(&p, &white, &stroke, Transform::identity(), None);
        }
    }

    // Center viewfinder capture lens dot
    if let Some(dot) = PathBuilder::from_circle(s * 0.5, s * 0.5, s * 0.12) {
        let mut accent_dot = Paint {
            anti_alias: true,
            ..Default::default()
        };
        accent_dot.set_color(Color::from_rgba8(118, 214, 255, 255));
        pixmap.fill_path(
            &dot,
            &accent_dot,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    // Un-premultiply RGBA for IconData / HICON
    let mut out = vec![0u8; pixmap.data().len()];
    for (src, dst) in pixmap.data().chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let a = src[3];
        if a == 255 {
            dst.copy_from_slice(src);
        } else if a == 0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            let af = a as f32 / 255.0;
            dst[0] = ((src[0] as f32 / af).min(255.0)) as u8;
            dst[1] = ((src[1] as f32 / af).min(255.0)) as u8;
            dst[2] = ((src[2] as f32 / af).min(255.0)) as u8;
            dst[3] = a;
        }
    }
    out
}

unsafe fn create_hicon_from_rgba(rgba: &[u8], w: i32, h: i32) -> Option<HICON> {
    unsafe {
        let hdc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbmp_color) = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = ReleaseDC(None, hdc);
            return None;
        };
        let _ = ReleaseDC(None, hdc);
        if bits.is_null() {
            let _ = DeleteObject(hbmp_color.into());
            return None;
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        for (s, d) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = s[3]; // A
        }

        let hbmp_mask = CreateBitmap(w, h, 1, 1, None);
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbmp_mask,
            hbmColor: hbmp_color,
        };
        let hicon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hbmp_color.into());
        let _ = DeleteObject(hbmp_mask.into());
        hicon
    }
}

/// Encodes multi-resolution PNG-in-ICO bytes (16, 32, 48, 256 px) matching our Fluent app icon.
#[cfg(test)]
pub fn build_app_ico_bytes() -> Vec<u8> {
    let sizes: [u32; 4] = [16, 32, 48, 256];
    let mut pngs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for s in sizes {
        let rgba = build_app_icon_rgba(s);
        let img = image::RgbaImage::from_raw(s, s, rgba).expect("valid rgba");
        let mut buf = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut buf);
        img.write_to(&mut cursor, image::ImageFormat::Png)
            .expect("png encode");
        pngs.push((s, buf));
    }

    let count = pngs.len() as u16;
    let mut out = Vec::new();
    // ICONDIR header: reserved (0), type (1 = ICO), count
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset: u32 = 6 + (pngs.len() as u32) * 16;
    for (s, png) in &pngs {
        let dim = if *s >= 256 { 0u8 } else { *s as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // color planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &pngs {
        out.extend_from_slice(png);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_icon_ico_format_and_asset() {
        let ico = build_app_ico_bytes();
        // ICO header check: 0, 0, 1, 0, 4, 0
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 4, 0]);
        let path = std::path::Path::new("assets/screen-grab.ico");
        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(path, &ico).expect("write assets/screen-grab.ico");
        }
        assert!(path.exists());
    }
}
