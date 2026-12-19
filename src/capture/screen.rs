use crate::model::RectI;
use image::RgbaImage;
use std::mem::size_of;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HBITMAP,
    HDC, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::{BOOL, PCWSTR};

/// Ensure the process operates in crisp physical pixels across mixed-DPI multi-monitor setups.
pub fn enable_per_monitor_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Bounds of the entire virtual desktop spanning all connected monitors.
pub fn virtual_screen_rect() -> RectI {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        RectI::new(x, y, w, h)
    }
}

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub rect: RectI,
    pub name: String,
    pub is_primary: bool,
}

/// Enumerates all active monitors with their physical virtual-screen pixel coordinates.
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    unsafe extern "system" fn callback(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _) }.as_bool()
        {
            let r = info.monitorInfo.rcMonitor;
            let is_primary = (info.monitorInfo.dwFlags & 1) != 0;
            let nul_pos = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let dev_name = String::from_utf16_lossy(&info.szDevice[..nul_pos]);
            let label = if is_primary {
                format!("Primary Display ({}×{})", r.right - r.left, r.bottom - r.top)
            } else {
                format!(
                    "Display {} ({}×{})",
                    list.len() + 1,
                    r.right - r.left,
                    r.bottom - r.top
                )
            };
            let _ = dev_name;
            list.push(MonitorInfo {
                rect: RectI::from_ltrb(r.left, r.top, r.right, r.bottom),
                name: label,
                is_primary,
            });
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut monitors as *mut Vec<MonitorInfo> as isize),
        );
    }
    monitors
}

/// A frozen snapshot of the entire virtual desktop stored as top-down 32-bit BGRA pixels.
/// Keeping it in BGRA lets the Win32 fullscreen overlay blit it with zero color conversion.
#[derive(Clone)]
pub struct FrozenDesktop {
    pub rect: RectI,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl FrozenDesktop {
    /// Captures the entire virtual desktop instantly into memory (freezes the screen).
    pub fn capture() -> Result<Self, String> {
        let rect = virtual_screen_rect();
        if rect.is_empty() {
            return Err("Virtual screen dimensions are empty".to_string());
        }
        let bgra = capture_bgra_rect(rect)?;
        Ok(Self {
            rect,
            width: rect.width as u32,
            height: rect.height as u32,
            bgra,
        })
    }

    /// Crops a virtual-screen rectangle out of this frozen desktop and converts BGRA -> RGBA.
    pub fn crop_to_rgba(&self, screen_rect: RectI) -> RgbaImage {
        let clipped = screen_rect.intersect(&self.rect);
        if clipped.is_empty() {
            return RgbaImage::new(1, 1);
        }
        let rel_x = (clipped.x - self.rect.x) as usize;
        let rel_y = (clipped.y - self.rect.y) as usize;
        let w = clipped.width as usize;
        let h = clipped.height as usize;
        let src_stride = (self.width as usize) * 4;

        let mut out = vec![0u8; w * h * 4];
        for row in 0..h {
            let src_start = (rel_y + row) * src_stride + rel_x * 4;
            let dst_start = row * w * 4;
            let src_slice = &self.bgra[src_start..src_start + w * 4];
            let dst_slice = &mut out[dst_start..dst_start + w * 4];
            for (src_px, dst_px) in src_slice.chunks_exact(4).zip(dst_slice.chunks_exact_mut(4)) {
                dst_px[0] = src_px[2]; // R
                dst_px[1] = src_px[1]; // G
                dst_px[2] = src_px[0]; // B
                dst_px[3] = 255;       // A
            }
        }
        RgbaImage::from_raw(w as u32, h as u32, out).unwrap_or_else(|| RgbaImage::new(1, 1))
    }
}

/// Captures an arbitrary screen rectangle directly as an `RgbaImage`.
pub fn capture_screen_rect_rgba(rect: RectI) -> Result<RgbaImage, String> {
    if rect.is_empty() {
        return Err("Capture rectangle is empty".to_string());
    }
    let mut bgra = capture_bgra_rect(rect)?;
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2); // B <-> R
        px[3] = 255;
    }
    RgbaImage::from_raw(rect.width as u32, rect.height as u32, bgra)
        .ok_or_else(|| "Failed to build RgbaImage from captured pixels".to_string())
}

/// Fast Win32 GDI BitBlt into a top-down 32-bit DIB section.
pub fn capture_bgra_rect(rect: RectI) -> Result<Vec<u8>, String> {
    if rect.is_empty() {
        return Err("Capture rectangle is empty".to_string());
    }
    let w = rect.width;
    let h = rect.height;

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(None) failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };

        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbitmap: HBITMAP = match CreateDIBSection(
            Some(mem_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        ) {
            Ok(bmp) => bmp,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };

        if hbitmap.is_invalid() || bits_ptr.is_null() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateDIBSection returned invalid handle".to_string());
        }

        let old_obj = SelectObject(mem_dc, hbitmap.into());
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        );

        let byte_len = (w as usize) * (h as usize) * 4;
        let mut buf = vec![0u8; byte_len];
        if blt_res.is_ok() {
            std::ptr::copy_nonoverlapping(bits_ptr as *const u8, buf.as_mut_ptr(), byte_len);
            // Force opaque alpha channel
            for px in buf.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        let _ = SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(hbitmap.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if let Err(e) = blt_res {
            return Err(format!("BitBlt failed: {e}"));
        }
        Ok(buf)
    }
}

/// Copies an RGBA image to the Windows clipboard in both CF_DIB (universal) and PNG formats.
pub fn copy_rgba_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return Err("Cannot copy empty image".to_string());
    }

    // Build CF_DIB payload (BITMAPINFOHEADER + bottom-up 32-bit BGRA pixels)
    let header_size = size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (w as usize) * (h as usize) * 4;
    let dib_size = header_size + pixel_bytes;

    let mut dib = vec![0u8; dib_size];
    let header = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: w as i32,
        biHeight: h as i32, // bottom-up for maximum Windows app compatibility
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            &header as *const BITMAPINFOHEADER as *const u8,
            dib.as_mut_ptr(),
            header_size,
        );
    }

    let raw = img.as_raw();
    let stride = (w as usize) * 4;
    for y in 0..(h as usize) {
        let src_row = (h as usize - 1 - y) * stride;
        let dst_row = header_size + y * stride;
        let src_slice = &raw[src_row..src_row + stride];
        let dst_slice = &mut dib[dst_row..dst_row + stride];
        for (src_px, dst_px) in src_slice.chunks_exact(4).zip(dst_slice.chunks_exact_mut(4)) {
            dst_px[0] = src_px[2]; // B
            dst_px[1] = src_px[1]; // G
            dst_px[2] = src_px[0]; // R
            dst_px[3] = src_px[3]; // A
        }
    }

    // Encode PNG bytes as well for apps that prefer PNG on clipboard
    let mut png_bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut png_bytes);
        let _ = img.write_to(&mut cursor, image::ImageFormat::Png);
    }

    unsafe {
        // Retry briefly in case another app has the clipboard open
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(Some(HWND::default())).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !opened {
            return Err("Failed to open Windows clipboard".to_string());
        }

        let _ = EmptyClipboard();

        // Set CF_DIB (format 8)
        if let Ok(hmem) = alloc_global_copy(&dib) {
            if SetClipboardData(8, Some(HANDLE(hmem.0))).is_err() {
                let _ = windows::Win32::Foundation::GlobalFree(Some(hmem));
            }
        }

        // Set "PNG" format
        if !png_bytes.is_empty() {
            let png_name: Vec<u16> = "PNG\0".encode_utf16().collect();
            let png_fmt = RegisterClipboardFormatW(PCWSTR(png_name.as_ptr()));
            if png_fmt != 0 {
                if let Ok(hmem) = alloc_global_copy(&png_bytes) {
                    if SetClipboardData(png_fmt, Some(HANDLE(hmem.0))).is_err() {
                        let _ = windows::Win32::Foundation::GlobalFree(Some(hmem));
                    }
                }
            }
        }

        let _ = CloseClipboard();
    }

    Ok(())
}

unsafe fn alloc_global_copy(data: &[u8]) -> Result<HGLOBAL, String> {
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len())
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = windows::Win32::Foundation::GlobalFree(Some(hmem));
            return Err("GlobalLock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
        let _ = GlobalUnlock(hmem);
        Ok(hmem)
    }
}
