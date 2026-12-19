use crate::capture::screen::capture_screen_rect_rgba;
use crate::model::RectI;
use image::RgbaImage;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, DeleteObject, EndPaint, GetStockObject, NULL_BRUSH, PAINTSTRUCT,
    PS_SOLID, Rectangle, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, SendInput, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, LWA_COLORKEY, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SetCursorPos,
    SetLayeredWindowAttributes, ShowWindow, TranslateMessage, WHEEL_DELTA, WM_ERASEBKGND,
    WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

pub struct ScrollCaptureConfig {
    pub step_delay_ms: u64,
    pub wheel_clicks: i32,
    pub max_frames: usize,
}

impl Default for ScrollCaptureConfig {
    fn default() -> Self {
        Self {
            step_delay_ms: 170,
            wheel_clicks: 4,
            max_frames: 45,
        }
    }
}

/// Automatically scrolls the target screen rectangle downward, captures frames, and stitches
/// them seamlessly into one tall image (handling sticky headers/footers and scrollbars).
pub fn capture_scrolling_region(
    rect: RectI,
    config: &ScrollCaptureConfig,
) -> Result<RgbaImage, String> {
    if rect.width < 32 || rect.height < 64 {
        return Err("Scrolling capture region is too small".to_string());
    }

    // Brief pause so the capture overlay has fully disappeared from DWM composition
    std::thread::sleep(Duration::from_millis(80));

    // Show a click-through border OUTSIDE `rect` so it never contaminates captured pixels
    let indicator = ScrollBorderIndicator::create(rect);

    // Move cursor to the interior of the scrollable region (avoiding scrollbars on the right)
    let cursor_x = rect.x + (rect.width * 2 / 5).max(16);
    let cursor_y = rect.y + (rect.height / 2).max(16);
    unsafe {
        let _ = SetCursorPos(cursor_x, cursor_y);
    }
    std::thread::sleep(Duration::from_millis(40));

    let first_frame = capture_screen_rect_rgba(rect)?;
    let mut frames: Vec<RgbaImage> = vec![first_frame];
    let mut unchanged_streak = 0u32;

    // Limit total stitched output height to prevent runaway memory on infinite-scroll feeds
    let max_frames = config.max_frames.clamp(2, 120);

    for _step in 0..max_frames {
        if let Some(ref ind) = indicator {
            ind.pump();
        }
        if is_escape_pressed() {
            break;
        }

        // Send vertical downward mouse wheel scroll
        send_wheel_scroll(-config.wheel_clicks.abs());

        // Wait for smooth scrolling / lazy rendering to settle, polling Esc responsively
        let wait_until = Instant::now() + Duration::from_millis(config.step_delay_ms.max(80));
        let mut aborted = false;
        while Instant::now() < wait_until {
            if let Some(ref ind) = indicator {
                ind.pump();
            }
            if is_escape_pressed() {
                aborted = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        if aborted {
            break;
        }

        let next_frame = capture_screen_rect_rgba(rect)?;
        let prev_frame = frames.last().unwrap();

        let diff = frame_interior_mad(prev_frame, &next_frame);
        if diff < 1.25 {
            unchanged_streak += 1;
            if unchanged_streak >= 2 {
                // Reached bottom of scrollable region!
                break;
            }
            continue;
        }
        unchanged_streak = 0;
        frames.push(next_frame);
    }

    drop(indicator);

    Ok(stitch_vertical_frames(&frames))
}

fn is_escape_pressed() -> bool {
    unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
}

fn send_wheel_scroll(clicks: i32) {
    let delta = clicks * (WHEEL_DELTA as i32);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: MOUSE_EVENT_FLAGS(MOUSEEVENTF_WHEEL.0),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

/// Stitches a sequence of vertically scrolled frames of identical dimensions into a single
/// continuous `RgbaImage`, automatically detecting sticky headers, sticky footers, and exact
/// pixel scroll offsets.
pub fn stitch_vertical_frames(frames: &[RgbaImage]) -> RgbaImage {
    if frames.is_empty() {
        return RgbaImage::new(1, 1);
    }
    if frames.len() == 1 {
        return frames[0].clone();
    }

    let w = frames[0].width() as usize;
    let h = frames[0].height() as usize;
    if w == 0 || h < 16 {
        return frames[0].clone();
    }

    // Horizontal matching slice (ignores right-side scrollbar ~24px)
    let x_start = (w / 40).min(8);
    let x_end = if w > 48 { w - 26 } else { w };

    // Estimate sticky top/bottom margins across the first few transitions
    let mut sticky_top = h / 3;
    let mut sticky_bottom = h / 4;
    let sample_pairs = (frames.len() - 1).min(4);
    for i in 0..sample_pairs {
        let (st, sb) = detect_sticky_bands(&frames[i], &frames[i + 1], x_start, x_end);
        sticky_top = sticky_top.min(st);
        sticky_bottom = sticky_bottom.min(sb);
    }
    // Keep a healthy scrolling interior
    if sticky_top + sticky_bottom + 48 >= h {
        sticky_top = 0;
        sticky_bottom = 0;
    }

    let inner_bottom = h - sticky_bottom;
    let row_bytes = w * 4;

    // Output starts with the top + interior of frame 0 (up to sticky_bottom)
    let mut stitched_rows: Vec<u8> = Vec::with_capacity(inner_bottom * row_bytes * 2);
    stitched_rows.extend_from_slice(&frames[0].as_raw()[..inner_bottom * row_bytes]);

    let max_output_height = 28_000usize;
    let mut current_height = inner_bottom;

    for pair in frames.windows(2) {
        let prev = &pair[0];
        let curr = &pair[1];
        if prev.width() != curr.width() || prev.height() != curr.height() {
            continue;
        }

        if let Some(dy) =
            find_vertical_scroll_offset(prev, curr, sticky_top, sticky_bottom, x_start, x_end)
        {
            if dy == 0 {
                continue;
            }
            if current_height + dy > max_output_height {
                break;
            }
            let src_start_row = inner_bottom - dy;
            let raw = curr.as_raw();
            stitched_rows
                .extend_from_slice(&raw[src_start_row * row_bytes..inner_bottom * row_bytes]);
            current_height += dy;
        }
    }

    // Append sticky footer once from the last frame
    if sticky_bottom > 0 {
        let last_raw = frames.last().unwrap().as_raw();
        stitched_rows.extend_from_slice(&last_raw[inner_bottom * row_bytes..h * row_bytes]);
        current_height += sticky_bottom;
    }

    RgbaImage::from_raw(w as u32, current_height as u32, stitched_rows)
        .unwrap_or_else(|| frames[0].clone())
}

/// Computes mean absolute RGB difference between two frames in the interior (excluding scrollbar).
fn frame_interior_mad(a: &RgbaImage, b: &RgbaImage) -> f32 {
    let w = a.width() as usize;
    let h = a.height() as usize;
    if w != b.width() as usize || h != b.height() as usize || w == 0 || h == 0 {
        return 255.0;
    }
    let x_start = (w / 40).min(8);
    let x_end = if w > 48 { w - 26 } else { w };
    let a_raw = a.as_raw();
    let b_raw = b.as_raw();

    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (0..h).step_by(3) {
        let row_off = y * w * 4;
        for x in (x_start..x_end).step_by(4) {
            let idx = row_off + x * 4;
            sum += (a_raw[idx] as i32 - b_raw[idx] as i32).unsigned_abs() as u64
                + (a_raw[idx + 1] as i32 - b_raw[idx + 1] as i32).unsigned_abs() as u64
                + (a_raw[idx + 2] as i32 - b_raw[idx + 2] as i32).unsigned_abs() as u64;
            count += 3;
        }
    }
    if count == 0 {
        0.0
    } else {
        sum as f32 / count as f32
    }
}

/// Detects fixed/sticky rows at the very top and bottom that remain unchanged across scrolls.
fn detect_sticky_bands(
    prev: &RgbaImage,
    curr: &RgbaImage,
    x_start: usize,
    x_end: usize,
) -> (usize, usize) {
    let h = prev.height() as usize;
    let max_top = h / 3;
    let max_bot = h / 4;

    let mut top = 0usize;
    while top < max_top && row_mad(prev, top, curr, top, x_start, x_end, 2) < 2.5 {
        top += 1;
    }

    let mut bot = 0usize;
    while bot < max_bot
        && top + bot + 48 < h
        && row_mad(prev, h - 1 - bot, curr, h - 1 - bot, x_start, x_end, 2) < 2.5
    {
        bot += 1;
    }

    // Back off slightly from uniform padding bands only if the entire interior is small
    (top, bot)
}

fn row_mad(
    a: &RgbaImage,
    ya: usize,
    b: &RgbaImage,
    yb: usize,
    x_start: usize,
    x_end: usize,
    x_step: usize,
) -> f32 {
    let w = a.width() as usize;
    let a_raw = a.as_raw();
    let b_raw = b.as_raw();
    let ra = ya * w * 4;
    let rb = yb * w * 4;
    let mut sum = 0u64;
    let mut count = 0u64;
    for x in (x_start..x_end).step_by(x_step) {
        let ia = ra + x * 4;
        let ib = rb + x * 4;
        sum += (a_raw[ia] as i32 - b_raw[ib] as i32).unsigned_abs() as u64
            + (a_raw[ia + 1] as i32 - b_raw[ib + 1] as i32).unsigned_abs() as u64
            + (a_raw[ia + 2] as i32 - b_raw[ib + 2] as i32).unsigned_abs() as u64;
        count += 3;
    }
    if count == 0 {
        0.0
    } else {
        sum as f32 / count as f32
    }
}

/// Two-stage coarse-to-fine overlap search finding the exact downward scroll offset `dy`.
fn find_vertical_scroll_offset(
    prev: &RgbaImage,
    curr: &RgbaImage,
    sticky_top: usize,
    sticky_bottom: usize,
    x_start: usize,
    x_end: usize,
) -> Option<usize> {
    let h = prev.height() as usize;
    let inner_bottom = h - sticky_bottom;
    let inner_h = inner_bottom.saturating_sub(sticky_top);
    let min_overlap = 24usize.min(inner_h / 3);
    if inner_h <= min_overlap + 4 {
        return None;
    }

    // Stage 1: Compact 64-sample luminance row signatures for ultra-fast coarse scan (<2ms)
    const SIG_SAMPLES: usize = 64;
    let sig_prev = build_row_signatures(prev, sticky_top, inner_bottom, x_start, x_end, SIG_SAMPLES);
    let sig_curr = build_row_signatures(curr, sticky_top, inner_bottom, x_start, x_end, SIG_SAMPLES);

    let max_dy = inner_h - min_overlap;
    let mut candidates: Vec<(f32, usize)> = Vec::with_capacity(max_dy);

    for dy in 2..=max_dy {
        let overlap = inner_h - dy;
        let row_step = (overlap / 36).max(1);
        let mut total_diff = 0u64;
        let mut rows_checked = 0u64;
        let mut k = 0;
        while k < overlap {
            let sp = &sig_prev[dy + k];
            let sc = &sig_curr[k];
            for i in 0..SIG_SAMPLES {
                total_diff += (sp[i] as i32 - sc[i] as i32).unsigned_abs() as u64;
            }
            rows_checked += 1;
            k += row_step;
        }
        let mad = total_diff as f32 / (rows_checked * SIG_SAMPLES as u64).max(1) as f32;
        candidates.push((mad, dy));
    }

    candidates.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    // Stage 2: Full-RGB verification on top 8 candidates + local +/-2 pixel refinement
    let mut best_dy = None;
    let mut best_score = f32::MAX;

    let mut tested = vec![false; max_dy + 1];
    for &(_coarse_mad, cand_dy) in candidates.iter().take(8) {
        let lo = cand_dy.saturating_sub(2).max(1);
        let hi = (cand_dy + 2).min(max_dy);
        for dy in lo..=hi {
            if tested[dy] {
                continue;
            }
            tested[dy] = true;
            let overlap = inner_h - dy;
            let row_step = (overlap / 64).max(1);
            let mut sum = 0.0f32;
            let mut n = 0usize;
            let mut k = 0;
            while k < overlap {
                sum += row_mad(
                    prev,
                    sticky_top + dy + k,
                    curr,
                    sticky_top + k,
                    x_start,
                    x_end,
                    2,
                );
                n += 1;
                k += row_step;
            }
            let fine_mad = sum / (n.max(1) as f32);
            // Slight tie-breaker favoring larger overlap when MAD is essentially identical
            let score = fine_mad + (dy as f32) * 0.0002;
            if score < best_score {
                best_score = score;
                best_dy = Some(dy);
            }
        }
    }

    // Reject completely unrelated frames (e.g. user switched windows mid-scroll)
    if best_score < 22.0 {
        best_dy
    } else {
        None
    }
}

fn build_row_signatures(
    img: &RgbaImage,
    y_start: usize,
    y_end: usize,
    x_start: usize,
    x_end: usize,
    samples: usize,
) -> Vec<Vec<u8>> {
    let w = img.width() as usize;
    let raw = img.as_raw();
    let span = (x_end.saturating_sub(x_start)).max(1);
    let mut out = Vec::with_capacity(y_end - y_start);

    for y in y_start..y_end {
        let row_off = y * w * 4;
        let mut sig = Vec::with_capacity(samples);
        for s in 0..samples {
            let x = x_start + (s * span) / samples;
            let idx = row_off + x.min(w - 1) * 4;
            let luma = ((raw[idx] as u32 * 77
                + raw[idx + 1] as u32 * 150
                + raw[idx + 2] as u32 * 29)
                >> 8) as u8;
            sig.push(luma);
        }
        out.push(sig);
    }
    out
}

/// Thin click-through topmost outline rendered strictly OUTSIDE the scroll capture rect
/// so the user sees what is being captured without contaminating the screenshot.
struct ScrollBorderIndicator {
    hwnd: HWND,
}

impl ScrollBorderIndicator {
    fn create(rect: RectI) -> Option<Self> {
        let pad = 4;
        let bx = rect.x - pad;
        let by = rect.y - pad;
        let bw = rect.width + pad * 2;
        let bh = rect.height + pad * 2;

        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
            let class_name: Vec<u16> = "ScreenGrabScrollBorder\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(border_wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                bx,
                by,
                bw,
                bh,
                None,
                None,
                Some(hinstance),
                None,
            )
            .ok()?;

            // Chroma-key pure magenta (0x00FF00FF) as transparent so only the border is visible
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0x00_FF_00_FF), 255, LWA_COLORKEY);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(Self { hwnd })
        }
    }

    fn pump(&self) {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(self.hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for ScrollBorderIndicator {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_invalid() {
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                    let key_brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(COLORREF(
                        0x00_FF_00_FF,
                    ));
                    windows::Win32::Graphics::Gdi::FillRect(hdc, &rc, key_brush);
                    let _ = DeleteObject(key_brush.into());

                    let pen = CreatePen(PS_SOLID, 3, COLORREF(0x00_0B_BE_FF));
                    let old_p = SelectObject(hdc, pen.into());
                    let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                    let _ = Rectangle(hdc, 1, 1, rc.right - 1, rc.bottom - 1);
                    let _ = SelectObject(hdc, old_b);
                    let _ = SelectObject(hdc, old_p);
                    let _ = DeleteObject(pen.into());
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// Generates a rich synthetic tall page with distinct horizontal bands and text-like patterns.
    fn make_synthetic_page(w: u32, total_h: u32) -> RgbaImage {
        let mut img = RgbaImage::new(w, total_h);
        for y in 0..total_h {
            for x in 0..w {
                let band = (y / 24) * 37;
                let r = ((x * 3 + y * 5 + band) % 251) as u8;
                let g = ((x * 7 + y * 2 + band * 2) % 239) as u8;
                let b = ((x * 11 + y * 13 + band) % 227) as u8;
                img.put_pixel(x, y, Rgba([r, g, b, 255]));
            }
        }
        img
    }

    #[test]
    fn test_stitch_exact_vertical_scroll() {
        let w = 300;
        let page_h = 900;
        let view_h = 300;
        let page = make_synthetic_page(w, page_h);

        let offsets = [0u32, 120, 260, 410, 540, 600];
        let mut frames = Vec::new();
        for &off in &offsets {
            let mut f = RgbaImage::new(w, view_h);
            for y in 0..view_h {
                for x in 0..w {
                    f.put_pixel(x, y, *page.get_pixel(x, off + y));
                }
            }
            frames.push(f);
        }

        let stitched = stitch_vertical_frames(&frames);
        assert_eq!(stitched.width(), w);
        assert_eq!(stitched.height(), page_h);
        assert_eq!(stitched.as_raw(), page.as_raw());
    }

    #[test]
    fn test_stitch_with_sticky_header_and_footer() {
        let w = 320;
        let header_h = 36u32;
        let footer_h = 24u32;
        let inner_view_h = 240u32;
        let view_h = header_h + inner_view_h + footer_h;
        let content_h = 620u32;

        let content = make_synthetic_page(w, content_h);
        let offsets = [0u32, 110, 230, 380];
        let mut frames = Vec::new();

        for &off in &offsets {
            let mut f = RgbaImage::new(w, view_h);
            // Sticky header
            for y in 0..header_h {
                for x in 0..w {
                    f.put_pixel(x, y, Rgba([30, 40, 60, 255]));
                }
            }
            // Scrolling content
            for y in 0..inner_view_h {
                for x in 0..w {
                    f.put_pixel(x, header_h + y, *content.get_pixel(x, off + y));
                }
            }
            // Sticky footer
            for y in 0..footer_h {
                for x in 0..w {
                    f.put_pixel(x, header_h + inner_view_h + y, Rgba([20, 25, 35, 255]));
                }
            }
            frames.push(f);
        }

        let stitched = stitch_vertical_frames(&frames);
        assert_eq!(stitched.width(), w);
        assert_eq!(stitched.height(), header_h + content_h + footer_h);
    }
}
