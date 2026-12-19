use crate::capture::regions::{find_scrollable_at, pick_region_at};
use crate::capture::screen::{FrozenDesktop, MonitorInfo, enumerate_monitors};
use crate::model::{CaptureMode, DetectedRegion, RectI, RegionKind};
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, COLORONCOLOR, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DIB_RGB_COLORS,
    DT_CENTER, DT_NOCLIP, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FillRect, GetDC,
    GetStockObject, HBITMAP, HBRUSH, HDC, HFONT, HPEN, InvalidateRect, LineTo, MoveToEx,
    NULL_BRUSH, PAINTSTRUCT, PS_SOLID, Rectangle, ReleaseDC, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_ESCAPE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, IDC_CROSS, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
    SW_SHOW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    GWLP_USERDATA, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

#[derive(Debug, Clone)]
pub enum OverlayResult {
    Cancelled,
    StaticCapture {
        rect: RectI,
        mode: CaptureMode,
        label: String,
    },
    ScrollCapture {
        rect: RectI,
        label: String,
    },
}

struct OverlayState {
    origin: RectI,
    regions: Vec<DetectedRegion>,
    monitors: Vec<MonitorInfo>,
    mode: CaptureMode,
    show_magnifier: bool,

    // Cached offscreen GDI surfaces
    bright_dc: HDC,
    bright_bmp: HBITMAP,
    dim_dc: HDC,
    dim_bmp: HBITMAP,
    back_dc: HDC,
    back_bmp: HBITMAP,
    font_ui: HFONT,
    font_bold: HFONT,

    // Live interaction state (in virtual-screen coordinates)
    cursor_x: i32,
    cursor_y: i32,
    mouse_down: bool,
    dragging: bool,
    drag_start_x: i32,
    drag_start_y: i32,
    scroll_badge_rect: Option<RectI>,
    scroll_target: Option<(RectI, String)>,

    result: OverlayResult,
}

impl OverlayState {
    fn to_local_x(&self, sx: i32) -> i32 {
        sx - self.origin.x
    }

    fn to_local_y(&self, sy: i32) -> i32 {
        sy - self.origin.y
    }

    fn current_selection(&self) -> (Option<RectI>, String, bool) {
        if self.dragging {
            let r = RectI::from_ltrb(
                self.drag_start_x,
                self.drag_start_y,
                self.cursor_x,
                self.cursor_y,
            )
            .intersect(&self.origin);
            let label = if self.mode == CaptureMode::Scrolling {
                "Custom Scrolling Region".to_string()
            } else {
                "Custom Region".to_string()
            };
            return (Some(r), label, self.mode == CaptureMode::Scrolling);
        }

        if let Some(reg) = pick_region_at(&self.regions, self.cursor_x, self.cursor_y, self.mode) {
            let is_scroll =
                reg.scrollable_v || reg.scrollable_h || self.mode == CaptureMode::Scrolling;
            let tag = format!("{} • {}", reg.kind.label(), reg.label);
            (Some(reg.rect), tag, is_scroll)
        } else {
            (None, String::new(), false)
        }
    }

    fn update_scroll_badge(&mut self) {
        if self.dragging || self.mode == CaptureMode::FullScreen {
            self.scroll_badge_rect = None;
            self.scroll_target = None;
            return;
        }
        if let Some(scroll_reg) = find_scrollable_at(&self.regions, self.cursor_x, self.cursor_y) {
            let r = scroll_reg.rect;
            let badge_w = 216;
            let badge_h = 34;
            let bx = r.x + (r.width - badge_w) / 2;
            let by = (r.bottom() - badge_h - 18).max(r.y + 8);
            self.scroll_badge_rect = Some(RectI::new(bx, by, badge_w, badge_h));
            self.scroll_target = Some((r, scroll_reg.label.clone()));
        } else {
            self.scroll_badge_rect = None;
            self.scroll_target = None;
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.is_invalid() {
                return;
            }

            let w = self.origin.width;
            let h = self.origin.height;

            // 1. Blit pre-dimmed frozen desktop into backbuffer
            let _ = BitBlt(self.back_dc, 0, 0, w, h, Some(self.dim_dc), 0, 0, SRCCOPY);

            // 2. Highlight active region or drawn selection in full brightness
            let (sel_opt, sel_label, is_scroll_candidate) = self.current_selection();
            if let Some(sel) = sel_opt {
                if !sel.is_empty() {
                    let lx = self.to_local_x(sel.x);
                    let ly = self.to_local_y(sel.y);
                    let _ = BitBlt(
                        self.back_dc,
                        lx,
                        ly,
                        sel.width,
                        sel.height,
                        Some(self.bright_dc),
                        lx,
                        ly,
                        SRCCOPY,
                    );

                    // Crisp accent border around selection
                    let border_color = if self.mode == CaptureMode::Scrolling {
                        COLORREF(0x00_F8_BD_38) // cyan-sky BGR
                    } else if self.dragging {
                        COLORREF(0x00_3B_82_F6) // warm orange-amber BGR? Wait: RGB(246,130,59) -> BGR 0x003B82F6
                    } else if is_scroll_candidate {
                        COLORREF(0x00_0B_BE_FF) // gold/amber RGB(255, 190, 11)
                    } else {
                        COLORREF(0x00_0B_BE_FF) // classic Snagit amber-gold
                    };
                    draw_rect_outline(self.back_dc, lx, ly, sel.width, sel.height, border_color, 2);

                    // Dimension & region tag pill
                    let info_text = format!(
                        " {} × {}   {} ",
                        sel.width,
                        sel.height,
                        truncate_str(&sel_label, 42)
                    );
                    let pill_w = ((info_text.chars().count() as i32) * 8 + 18).clamp(110, 480);
                    let pill_h = 26;
                    let mut px = lx.clamp(6, (w - pill_w - 6).max(6));
                    let mut py = ly - pill_h - 6;
                    if py < 6 {
                        py = (ly + sel.height + 6).min(h - pill_h - 6);
                    }
                    if py < 6 {
                        py = ly + 8;
                        px = lx + 8;
                    }
                    draw_pill(
                        self.back_dc,
                        self.font_ui,
                        px,
                        py,
                        pill_w,
                        pill_h,
                        COLORREF(0x00_20_1A_16),
                        border_color,
                        COLORREF(0x00_F8_F8_F8),
                        &info_text,
                    );
                }
            }

            // 3. Precision crosshair guides spanning active monitor
            let cx = self.to_local_x(self.cursor_x);
            let cy = self.to_local_y(self.cursor_y);
            if !self.dragging {
                draw_crosshair(self.back_dc, cx, cy, w, h, COLORREF(0x00_0B_BE_FF));
            }

            // 4. Floating Scrollable Region capture button (when hovering a scrollable area)
            if let Some(badge) = self.scroll_badge_rect {
                let bx = self.to_local_x(badge.x);
                let by = self.to_local_y(badge.y);
                let hovered = badge.contains(self.cursor_x, self.cursor_y);
                let bg = if hovered {
                    COLORREF(0x00_16_9E_FF) // bright orange-amber on hover
                } else {
                    COLORREF(0x00_2B_22_1A) // dark charcoal
                };
                let fg = if hovered {
                    COLORREF(0x00_10_10_10)
                } else {
                    COLORREF(0x00_0B_BE_FF)
                };
                draw_pill(
                    self.back_dc,
                    self.font_bold,
                    bx,
                    by,
                    badge.width,
                    badge.height,
                    bg,
                    COLORREF(0x00_0B_BE_FF),
                    fg,
                    "▼  Capture Scrolling Region  (S)",
                );
            }

            // 5. Pixel Magnifier Loupe near cursor
            if self.show_magnifier {
                self.draw_magnifier(cx, cy, w, h);
            }

            // 6. Top-center HUD bar on primary monitor
            self.draw_hud_bar();

            // 7. Present backbuffer in one flicker-free BitBlt
            let _ = BitBlt(hdc, 0, 0, w, h, Some(self.back_dc), 0, 0, SRCCOPY);
            let _ = EndPaint(hwnd, &ps);
        }
    }

    unsafe fn draw_magnifier(&self, cx: i32, cy: i32, w: i32, h: i32) {
        let box_size = 128;
        let sample_radius = 16; // 32x32 pixels zoomed 4x -> 128x128
        let footer_h = 24;
        let total_h = box_size + footer_h;

        let mut mx = cx + 24;
        let mut my = cy + 24;
        if mx + box_size + 8 > w {
            mx = cx - box_size - 24;
        }
        if my + total_h + 8 > h {
            my = cy - total_h - 24;
        }
        mx = mx.clamp(6, (w - box_size - 6).max(6));
        my = my.clamp(6, (h - total_h - 6).max(6));

        unsafe {
            // Background frame
            let bg_brush = CreateSolidBrush(COLORREF(0x00_1B_17_14));
            let frame_rect = RECT {
                left: mx - 2,
                top: my - 2,
                right: mx + box_size + 2,
                bottom: my + total_h + 2,
            };
            FillRect(self.back_dc, &frame_rect, bg_brush);
            let _ = DeleteObject(bg_brush.into());

            // Zoomed pixels from bright frozen desktop
            let _ = SetStretchBltMode(self.back_dc, COLORONCOLOR);
            let src_x = (cx - sample_radius).clamp(0, (w - sample_radius * 2).max(0));
            let src_y = (cy - sample_radius).clamp(0, (h - sample_radius * 2).max(0));
            let _ = StretchBlt(
                self.back_dc,
                mx,
                my,
                box_size,
                box_size,
                Some(self.bright_dc),
                src_x,
                src_y,
                sample_radius * 2,
                sample_radius * 2,
                SRCCOPY,
            );

            // Center crosshair inside loupe
            let pen = CreatePen(PS_SOLID, 1, COLORREF(0x00_0B_BE_FF));
            let old_pen = SelectObject(self.back_dc, pen.into());
            let mid_x = mx + box_size / 2;
            let mid_y = my + box_size / 2;
            let _ = MoveToEx(self.back_dc, mx, mid_y, None);
            let _ = LineTo(self.back_dc, mx + box_size, mid_y);
            let _ = MoveToEx(self.back_dc, mid_x, my, None);
            let _ = LineTo(self.back_dc, mid_x, my + box_size);
            let _ = SelectObject(self.back_dc, old_pen);
            let _ = DeleteObject(pen.into());

            // Outer border
            draw_rect_outline(
                self.back_dc,
                mx - 1,
                my - 1,
                box_size + 2,
                total_h + 2,
                COLORREF(0x00_64_5A_50),
                1,
            );

            // Coordinate readout
            let coords = format!("({}, {})", self.cursor_x, self.cursor_y);
            draw_text_centered(
                self.back_dc,
                self.font_ui,
                mx,
                my + box_size,
                box_size,
                footer_h,
                COLORREF(0x00_E5_E7_EB),
                &coords,
            );
        }
    }

    unsafe fn draw_hud_bar(&self) {
        let primary = self
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.monitors.first());
        let mon_rect = primary.map(|m| m.rect).unwrap_or(self.origin);

        let text = format!(
            "  Mode: {}  |  Click: Capture  •  Drag: Box  •  Tab: Mode  •  S: Scroll  •  F: Screen  •  Esc: Cancel  ",
            self.mode.label()
        );
        let pill_w = 720.min(mon_rect.width - 24);
        let pill_h = 34;
        let lx = self.to_local_x(mon_rect.x + (mon_rect.width - pill_w) / 2);
        let ly = self.to_local_y(mon_rect.y + 16);

        unsafe {
            draw_pill(
                self.back_dc,
                self.font_ui,
                lx,
                ly,
                pill_w,
                pill_h,
                COLORREF(0x00_20_1B_17),
                COLORREF(0x00_0B_BE_FF),
                COLORREF(0x00_F3_F4_F6),
                &text,
            );
        }
    }
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        unsafe {
            if !self.bright_bmp.is_invalid() {
                let _ = DeleteObject(self.bright_bmp.into());
            }
            if !self.bright_dc.is_invalid() {
                let _ = DeleteDC(self.bright_dc);
            }
            if !self.dim_bmp.is_invalid() {
                let _ = DeleteObject(self.dim_bmp.into());
            }
            if !self.dim_dc.is_invalid() {
                let _ = DeleteDC(self.dim_dc);
            }
            if !self.back_bmp.is_invalid() {
                let _ = DeleteObject(self.back_bmp.into());
            }
            if !self.back_dc.is_invalid() {
                let _ = DeleteDC(self.back_dc);
            }
            if !self.font_ui.is_invalid() {
                let _ = DeleteObject(self.font_ui.into());
            }
            if !self.font_bold.is_invalid() {
                let _ = DeleteObject(self.font_bold.into());
            }
        }
    }
}

/// Runs the native Win32 fullscreen frozen capture overlay synchronously on the calling thread
/// and returns the chosen capture rectangle/action (or `Cancelled`).
pub fn run_capture_overlay(
    desktop: &FrozenDesktop,
    regions: Vec<DetectedRegion>,
    initial_mode: CaptureMode,
    show_magnifier: bool,
) -> Result<OverlayResult, String> {
    let monitors = enumerate_monitors();

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(None) failed".to_string());
        }

        let (bright_dc, bright_bmp) =
            create_dib_surface(screen_dc, desktop.width as i32, desktop.height as i32, &desktop.bgra)?;

        // Build dimmed version (~48% brightness) once in ~2-3ms
        let mut dim_bgra = desktop.bgra.clone();
        for px in dim_bgra.chunks_exact_mut(4) {
            px[0] = ((px[0] as u16 * 122) >> 8) as u8;
            px[1] = ((px[1] as u16 * 122) >> 8) as u8;
            px[2] = ((px[2] as u16 * 122) >> 8) as u8;
            px[3] = 255;
        }
        let (dim_dc, dim_bmp) =
            create_dib_surface(screen_dc, desktop.width as i32, desktop.height as i32, &dim_bgra)?;

        let back_dc = CreateCompatibleDC(Some(screen_dc));
        let back_bmp =
            CreateCompatibleBitmap(screen_dc, desktop.width as i32, desktop.height as i32);
        SelectObject(back_dc, back_bmp.into());
        let _ = ReleaseDC(None, screen_dc);

        let font_ui = create_ui_font(15, 400);
        let font_bold = create_ui_font(15, 700);

        let mut cursor_pt = POINT::default();
        let _ = GetCursorPos(&mut cursor_pt);

        let mut state = Box::new(OverlayState {
            origin: desktop.rect,
            regions,
            monitors,
            mode: initial_mode,
            show_magnifier,
            bright_dc,
            bright_bmp,
            dim_dc,
            dim_bmp,
            back_dc,
            back_bmp,
            font_ui,
            font_bold,
            cursor_x: cursor_pt.x,
            cursor_y: cursor_pt.y,
            mouse_down: false,
            dragging: false,
            drag_start_x: cursor_pt.x,
            drag_start_y: cursor_pt.y,
            scroll_badge_rect: None,
            scroll_target: None,
            result: OverlayResult::Cancelled,
        });
        state.update_scroll_badge();

        let hinstance: HINSTANCE = GetModuleHandleW(None)
            .map(|m| m.into())
            .unwrap_or_default();
        let class_name: Vec<u16> = "ScreenGrabFrozenOverlayClass\0".encode_utf16().collect();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            desktop.rect.x,
            desktop.rect.y,
            desktop.rect.width,
            desktop.rect.height,
            None,
            None,
            Some(hinstance),
            None,
        )
        .map_err(|e| format!("Failed to create capture overlay window: {e}"))?;

        let state_ptr = &mut *state as *mut OverlayState as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Clear userdata before state drops
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let result = state.result.clone();
        Ok(result)
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_PAINT => {
            state.paint(hwnd);
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            state.cursor_x = state.origin.x + lx;
            state.cursor_y = state.origin.y + ly;

            if state.mouse_down && !state.dragging {
                let dx = (state.cursor_x - state.drag_start_x).abs();
                let dy = (state.cursor_y - state.drag_start_y).abs();
                if dx >= 5 || dy >= 5 {
                    state.dragging = true;
                }
            }
            state.update_scroll_badge();
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            state.cursor_x = state.origin.x + lx;
            state.cursor_y = state.origin.y + ly;

            // Check if user clicked the floating Scrollable Region button!
            if let Some(badge) = state.scroll_badge_rect {
                if badge.contains(state.cursor_x, state.cursor_y) {
                    if let Some((rect, label)) = state.scroll_target.clone() {
                        state.result = OverlayResult::ScrollCapture { rect, label };
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                        return LRESULT(0);
                    }
                }
            }

            state.mouse_down = true;
            state.dragging = false;
            state.drag_start_x = state.cursor_x;
            state.drag_start_y = state.cursor_y;
            unsafe {
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            if !state.mouse_down {
                return LRESULT(0);
            }
            state.mouse_down = false;
            unsafe {
                let _ = ReleaseCapture();
            }

            if state.dragging {
                let rect = RectI::from_ltrb(
                    state.drag_start_x,
                    state.drag_start_y,
                    state.cursor_x,
                    state.cursor_y,
                )
                .intersect(&state.origin);
                if rect.width >= 4 && rect.height >= 4 {
                    if state.mode == CaptureMode::Scrolling {
                        state.result = OverlayResult::ScrollCapture {
                            rect,
                            label: "Custom Scrolling Region".to_string(),
                        };
                    } else {
                        state.result = OverlayResult::StaticCapture {
                            rect,
                            mode: CaptureMode::Region,
                            label: "Drawn Region".to_string(),
                        };
                    }
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                } else {
                    state.dragging = false;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            } else if let Some(reg) =
                pick_region_at(&state.regions, state.cursor_x, state.cursor_y, state.mode)
            {
                if state.mode == CaptureMode::Scrolling {
                    state.result = OverlayResult::ScrollCapture {
                        rect: reg.rect,
                        label: reg.label.clone(),
                    };
                } else {
                    let eff_mode = match reg.kind {
                        RegionKind::Monitor => CaptureMode::FullScreen,
                        RegionKind::Window => CaptureMode::Window,
                        _ => CaptureMode::Region,
                    };
                    state.result = OverlayResult::StaticCapture {
                        rect: reg.rect,
                        mode: eff_mode,
                        label: reg.label.clone(),
                    };
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN => {
            state.result = OverlayResult::Cancelled;
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }

        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                state.result = OverlayResult::Cancelled;
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            } else if vk == VK_TAB.0 {
                state.mode = match state.mode {
                    CaptureMode::AllInOne => CaptureMode::Window,
                    CaptureMode::Window => CaptureMode::FullScreen,
                    CaptureMode::FullScreen => CaptureMode::Scrolling,
                    CaptureMode::Scrolling => CaptureMode::AllInOne,
                    CaptureMode::Region => CaptureMode::Window,
                };
                state.update_scroll_badge();
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if vk == b'S' as u16 {
                // Trigger scroll capture on the hovered scrollable or active region!
                if let Some((rect, label)) = state.scroll_target.clone() {
                    state.result = OverlayResult::ScrollCapture { rect, label };
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                } else if let Some(reg) =
                    pick_region_at(&state.regions, state.cursor_x, state.cursor_y, CaptureMode::Scrolling)
                {
                    state.result = OverlayResult::ScrollCapture {
                        rect: reg.rect,
                        label: reg.label.clone(),
                    };
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            } else if vk == b'F' as u16 {
                // Immediate full-screen capture of monitor under cursor
                if let Some(reg) =
                    pick_region_at(&state.regions, state.cursor_x, state.cursor_y, CaptureMode::FullScreen)
                {
                    state.result = OverlayResult::StaticCapture {
                        rect: reg.rect,
                        mode: CaptureMode::FullScreen,
                        label: reg.label.clone(),
                    };
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            } else if vk == b'A' as u16 {
                // Capture all monitors combined
                state.result = OverlayResult::StaticCapture {
                    rect: state.origin,
                    mode: CaptureMode::FullScreen,
                    label: "All Displays".to_string(),
                };
                unsafe {
                    let _ = DestroyWindow(hwnd);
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

unsafe fn create_dib_surface(
    screen_dc: HDC,
    width: i32,
    height: i32,
    bgra: &[u8],
) -> Result<(HDC, HBITMAP), String> {
    unsafe {
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        }
        SelectObject(mem_dc, hbmp.into());
        Ok((mem_dc, hbmp))
    }
}

unsafe fn create_ui_font(height: i32, weight: i32) -> HFONT {
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            FONT_CHARSET(0),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5), // CLEARTYPE_QUALITY
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

unsafe fn draw_rect_outline(
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    color: COLORREF,
    thickness: i32,
) {
    unsafe {
        let pen: HPEN = CreatePen(PS_SOLID, thickness, color);
        let old_pen = SelectObject(hdc, pen.into());
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = Rectangle(hdc, x, y, x + w, y + h);
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(pen.into());
    }
}

unsafe fn draw_crosshair(hdc: HDC, cx: i32, cy: i32, w: i32, h: i32, color: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        let old_pen = SelectObject(hdc, pen.into());
        let _ = MoveToEx(hdc, 0, cy, None);
        let _ = LineTo(hdc, w, cy);
        let _ = MoveToEx(hdc, cx, 0, None);
        let _ = LineTo(hdc, cx, h);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(pen.into());
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_pill(
    hdc: HDC,
    font: HFONT,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bg: COLORREF,
    border: COLORREF,
    fg: COLORREF,
    text: &str,
) {
    unsafe {
        let brush: HBRUSH = CreateSolidBrush(bg);
        let pen: HPEN = CreatePen(PS_SOLID, 1, border);
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, x, y, x + w, y + h, 10, 10);
        let _ = SelectObject(hdc, old_pen);
        let _ = SelectObject(hdc, old_brush);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(brush.into());

        draw_text_centered(hdc, font, x, y, w, h, fg, text);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_centered(
    hdc: HDC,
    font: HFONT,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    fg: COLORREF,
    text: &str,
) {
    unsafe {
        let old_font = SelectObject(hdc, font.into());
        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, fg);
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
        );
        let _ = SelectObject(hdc, old_font);
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
