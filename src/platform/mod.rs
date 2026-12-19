use crate::model::CaptureMode;
use crossbeam_channel::Sender;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    VK_SNAPSHOT,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GWLP_USERDATA, IDI_APPLICATION,
    LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::PCWSTR;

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

            // Add System Tray Icon
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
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
