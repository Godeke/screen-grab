use crate::capture::screen::enumerate_monitors;
use crate::model::{CaptureMode, DetectedRegion, RectI, RegionKind};
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationScrollPattern,
    IUIAutomationTreeWalker, UIA_CustomControlTypeId, UIA_DataGridControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_GroupControlTypeId,
    UIA_ListControlTypeId, UIA_MenuControlTypeId, UIA_PaneControlTypeId, UIA_ScrollPatternId,
    UIA_TabControlTypeId, UIA_TableControlTypeId, UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetClientRect,
    GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, WS_EX_TOOLWINDOW, WS_HSCROLL, WS_VSCROLL,
};
use windows::core::{BOOL, Interface};

/// Snapshot all visible monitors, windows, child panes, UI Automation regions, and scrollable areas
/// right at screen-freeze time so hover hit-testing in the overlay is instantaneous (<0.05ms) and
/// occlusion-accurate.
pub fn detect_all_regions(virtual_rect: RectI, exclude_pid: u32) -> Vec<DetectedRegion> {
    let mut regions: Vec<DetectedRegion> = Vec::with_capacity(256);

    // 1. Monitors (lowest z-order priority)
    let monitors = enumerate_monitors();
    for (idx, m) in monitors.into_iter().enumerate() {
        regions.push(DetectedRegion {
            rect: m.rect,
            kind: RegionKind::Monitor,
            label: m.name,
            scrollable_v: false,
            scrollable_h: false,
            hwnd: 0,
            z_order: usize::MAX - 100 + idx,
        });
    }

    // 2. Visible top-level windows in exact Z-order
    let top_windows = enumerate_top_windows(virtual_rect, exclude_pid);
    for (z_idx, win) in top_windows.iter().enumerate() {
        regions.push(DetectedRegion {
            rect: win.rect,
            kind: RegionKind::Window,
            label: win.title.clone(),
            scrollable_v: win.scrollable_v,
            scrollable_h: win.scrollable_h,
            hwnd: win.hwnd.0 as isize,
            z_order: z_idx,
        });

        // Window client body (excludes title bar / window chrome)
        if let Some(client_rect) = get_client_screen_rect(win.hwnd) {
            let clipped = client_rect.intersect(&win.rect);
            let inset_diff = (win.rect.width - clipped.width) + (win.rect.height - clipped.height);
            if clipped.width >= 80 && clipped.height >= 80 && inset_diff >= 20 {
                regions.push(DetectedRegion {
                    rect: clipped,
                    kind: if win.scrollable_v || win.scrollable_h {
                        RegionKind::ScrollableRegion
                    } else {
                        RegionKind::ClientArea
                    },
                    label: format!("{} (Body)", win.title),
                    scrollable_v: win.scrollable_v,
                    scrollable_h: win.scrollable_h,
                    hwnd: win.hwnd.0 as isize,
                    z_order: z_idx,
                });
            }
        }

        // Child HWNDs for the top 8 visible windows
        if z_idx < 8 {
            collect_child_hwnd_regions(win.hwnd, win.rect, z_idx, &win.title, &mut regions);
        }
    }

    // 3. UI Automation regions + ScrollPattern detection on top visible windows (time-budgeted)
    collect_uia_regions(&top_windows, virtual_rect, &mut regions);

    // 4. Deduplicate near-identical rects belonging to the same window (preferring scrollable/specific)
    deduplicate_regions(regions)
}

#[derive(Clone)]
struct TopWindowInfo {
    hwnd: HWND,
    rect: RectI,
    title: String,
    scrollable_v: bool,
    scrollable_h: bool,
}

fn enumerate_top_windows(virtual_rect: RectI, exclude_pid: u32) -> Vec<TopWindowInfo> {
    struct Ctx {
        virtual_rect: RectI,
        exclude_pid: u32,
        out: Vec<TopWindowInfo>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }

            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.exclude_pid {
                return BOOL(1);
            }

            // Skip DWM-cloaked windows (hidden UWP apps / virtual desktops)
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut _,
                size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }

            let class_name = get_class_name(hwnd);
            if matches!(
                class_name.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Windows.UI.Core.CoreWindow"
                    | "EdgeUiInputTopWndClass"
                    | "NativeHWNDHost"
            ) {
                // Keep taskbar only if explicitly hovered? Skip desktop background shells so Monitor wins.
                if class_name == "Progman" || class_name == "WorkerW" {
                    return BOOL(1);
                }
            }

            let title = get_window_title(hwnd);
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            // Skip invisible helper tool windows with no title
            if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && title.is_empty() {
                return BOOL(1);
            }

            let rect = get_window_visual_rect(hwnd).intersect(&ctx.virtual_rect);
            if rect.width < 32 || rect.height < 32 {
                return BOOL(1);
            }

            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let scrollable_v = (style & WS_VSCROLL.0) != 0;
            let scrollable_h = (style & WS_HSCROLL.0) != 0;

            let display_title = if title.is_empty() {
                if class_name.is_empty() {
                    "Window".to_string()
                } else {
                    class_name
                }
            } else {
                title
            };

            ctx.out.push(TopWindowInfo {
                hwnd,
                rect,
                title: display_title,
                scrollable_v,
                scrollable_h,
            });
        }
        BOOL(1)
    }

    let mut ctx = Ctx {
        virtual_rect,
        exclude_pid,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut ctx as *mut Ctx as isize),
        );
    }
    ctx.out
}

fn collect_child_hwnd_regions(
    parent: HWND,
    parent_rect: RectI,
    z_order: usize,
    parent_title: &str,
    out: &mut Vec<DetectedRegion>,
) {
    struct ChildCtx<'a> {
        parent_rect: RectI,
        z_order: usize,
        parent_title: &'a str,
        out: &'a mut Vec<DetectedRegion>,
        count: usize,
    }

    unsafe extern "system" fn child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut ChildCtx<'_>) };
        if ctx.count >= 48 {
            return BOOL(0);
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return BOOL(1);
            }
            let rect = RectI::from_ltrb(r.left, r.top, r.right, r.bottom).intersect(&ctx.parent_rect);
            if rect.width < 48 || rect.height < 48 {
                return BOOL(1);
            }
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let scrollable_v = (style & WS_VSCROLL.0) != 0;
            let scrollable_h = (style & WS_HSCROLL.0) != 0;
            let class_name = get_class_name(hwnd);
            let kind = if scrollable_v || scrollable_h {
                RegionKind::ScrollableRegion
            } else {
                RegionKind::UiRegion
            };
            ctx.out.push(DetectedRegion {
                rect,
                kind,
                label: if class_name.is_empty() {
                    ctx.parent_title.to_string()
                } else {
                    format!("{} — {}", ctx.parent_title, class_name)
                },
                scrollable_v,
                scrollable_h,
                hwnd: hwnd.0 as isize,
                z_order: ctx.z_order,
            });
            ctx.count += 1;
        }
        BOOL(1)
    }

    let mut ctx = ChildCtx {
        parent_rect,
        z_order,
        parent_title,
        out,
        count: 0,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(parent),
            Some(child_proc),
            LPARAM(&mut ctx as *mut ChildCtx<'_> as isize),
        );
    }
}

fn collect_uia_regions(
    top_windows: &[TopWindowInfo],
    virtual_rect: RectI,
    out: &mut Vec<DetectedRegion>,
) {
    let deadline = Instant::now() + Duration::from_millis(95);

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();

        let uia: Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);
        if let Ok(uia) = uia {
            if let Ok(walker) = uia.ControlViewWalker() {
                // Inspect the top 5 visible windows within the strict 95ms budget
                for (z_idx, win) in top_windows.iter().take(5).enumerate() {
                    if Instant::now() >= deadline {
                        break;
                    }
                    if let Ok(root) = uia.ElementFromHandle(win.hwnd) {
                        walk_uia_element(
                            &walker,
                            &root,
                            win.rect.intersect(&virtual_rect),
                            win.hwnd.0 as isize,
                            z_idx,
                            &win.title,
                            0,
                            5,
                            deadline,
                            out,
                        );
                    }
                }
            }
        }

        if should_uninit {
            CoUninitialize();
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn walk_uia_element(
    walker: &IUIAutomationTreeWalker,
    elem: &IUIAutomationElement,
    clip_rect: RectI,
    hwnd: isize,
    z_order: usize,
    win_title: &str,
    depth: usize,
    max_depth: usize,
    deadline: Instant,
    out: &mut Vec<DetectedRegion>,
) {
    if depth > max_depth || Instant::now() >= deadline || out.len() > 600 {
        return;
    }

    let mut is_container = depth == 0;
    let mut scrollable_v = false;
    let mut scrollable_h = false;

    if depth > 0 {
        let ctrl_type = unsafe { elem.CurrentControlType().map(|c| c.0).unwrap_or(0) };
        let is_document = ctrl_type == UIA_DocumentControlTypeId.0;
        is_container = matches!(
            ctrl_type,
            x if x == UIA_PaneControlTypeId.0
                || x == UIA_DocumentControlTypeId.0
                || x == UIA_ListControlTypeId.0
                || x == UIA_TreeControlTypeId.0
                || x == UIA_DataGridControlTypeId.0
                || x == UIA_TableControlTypeId.0
                || x == UIA_TabControlTypeId.0
                || x == UIA_GroupControlTypeId.0
                || x == UIA_CustomControlTypeId.0
                || x == UIA_EditControlTypeId.0
                || x == UIA_WindowControlTypeId.0
                || x == UIA_ToolBarControlTypeId.0
                || x == UIA_MenuControlTypeId.0
        );

        if is_container {
            if let Ok(r) = unsafe { elem.CurrentBoundingRectangle() } {
                let rect = RectI::from_ltrb(r.left, r.top, r.right, r.bottom).intersect(&clip_rect);
                if rect.width >= 56 && rect.height >= 48 {
                    // Check ScrollPattern!
                    if let Ok(pat_unk) = unsafe { elem.GetCurrentPattern(UIA_ScrollPatternId) } {
                        if let Ok(scroll_pat) = pat_unk.cast::<IUIAutomationScrollPattern>() {
                            scrollable_v = unsafe {
                                scroll_pat
                                    .CurrentVerticallyScrollable()
                                    .map(|b| b.as_bool())
                                    .unwrap_or(false)
                            };
                            scrollable_h = unsafe {
                                scroll_pat
                                    .CurrentHorizontallyScrollable()
                                    .map(|b| b.as_bool())
                                    .unwrap_or(false)
                            };
                        }
                    }

                    // Large Document controls (Chrome/Edge/Firefox/Electron/Word) are prime scroll targets
                    if is_document && rect.width >= 200 && rect.height >= 200 {
                        scrollable_v = true;
                    }

                    let elem_name = unsafe {
                        elem.CurrentName()
                            .map(|b| b.to_string())
                            .unwrap_or_default()
                    };
                    let label = if !elem_name.is_empty() && elem_name.len() <= 48 {
                        format!("{win_title} — {elem_name}")
                    } else if is_document {
                        format!("{win_title} (Document)")
                    } else {
                        win_title.to_string()
                    };

                    let kind = if scrollable_v || scrollable_h {
                        RegionKind::ScrollableRegion
                    } else {
                        RegionKind::UiRegion
                    };

                    out.push(DetectedRegion {
                        rect,
                        kind,
                        label,
                        scrollable_v,
                        scrollable_h,
                        hwnd,
                        z_order,
                    });
                }
            }
        }
    }

    if !is_container || depth == max_depth {
        return;
    }

    // Walk children (cap siblings per node so giant lists don't consume the budget)
    let Ok(mut child) = (unsafe { walker.GetFirstChildElement(elem) }) else {
        return;
    };
    let mut visited = 0usize;
    loop {
        if visited >= 24 || Instant::now() >= deadline {
            break;
        }
        unsafe {
            walk_uia_element(
                walker,
                &child,
                clip_rect,
                hwnd,
                z_order,
                win_title,
                depth + 1,
                max_depth,
                deadline,
                out,
            );
        }
        visited += 1;
        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => child = next,
            Err(_) => break,
        }
    }
}

fn deduplicate_regions(regions: Vec<DetectedRegion>) -> Vec<DetectedRegion> {
    let mut kept: Vec<DetectedRegion> = Vec::with_capacity(regions.len());
    for candidate in regions {
        if candidate.rect.is_empty() {
            continue;
        }
        let mut merged = false;
        for existing in &mut kept {
            if existing.z_order == candidate.z_order && rects_nearly_equal(existing.rect, candidate.rect, 6) {
                // Keep scrollable flag and prefer ScrollableRegion / Window over generic UiRegion
                existing.scrollable_v |= candidate.scrollable_v;
                existing.scrollable_h |= candidate.scrollable_h;
                if candidate.kind == RegionKind::ScrollableRegion
                    && existing.kind != RegionKind::Window
                    && existing.kind != RegionKind::Monitor
                {
                    existing.kind = RegionKind::ScrollableRegion;
                }
                merged = true;
                break;
            }
        }
        if !merged {
            kept.push(candidate);
        }
    }
    kept
}

fn rects_nearly_equal(a: RectI, b: RectI, tol: i32) -> bool {
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && (a.width - b.width).abs() <= tol
        && (a.height - b.height).abs() <= tol
}

/// Occlusion-aware region hit-test at virtual-screen pixel `(x, y)` for the given capture mode.
pub fn pick_region_at<'a>(
    regions: &'a [DetectedRegion],
    x: i32,
    y: i32,
    mode: CaptureMode,
) -> Option<&'a DetectedRegion> {
    match mode {
        CaptureMode::FullScreen => regions
            .iter()
            .find(|r| r.kind == RegionKind::Monitor && r.rect.contains(x, y)),

        CaptureMode::Window => {
            // Topmost window (minimum z_order) containing (x, y)
            let top_win = regions
                .iter()
                .filter(|r| r.kind == RegionKind::Window && r.rect.contains(x, y))
                .min_by_key(|r| r.z_order);
            top_win.or_else(|| {
                regions
                    .iter()
                    .find(|r| r.kind == RegionKind::Monitor && r.rect.contains(x, y))
            })
        }

        CaptureMode::AllInOne | CaptureMode::Region => {
            // Determine topmost top-level window at (x, y) so occluded windows never bleed through
            let top_z = regions
                .iter()
                .filter(|r| r.kind == RegionKind::Window && r.rect.contains(x, y))
                .map(|r| r.z_order)
                .min();

            if let Some(z) = top_z {
                // Pick the smallest meaningful sub-region inside that topmost window
                regions
                    .iter()
                    .filter(|r| r.z_order == z && r.rect.contains(x, y))
                    .min_by_key(|r| r.rect.area())
            } else {
                regions
                    .iter()
                    .find(|r| r.kind == RegionKind::Monitor && r.rect.contains(x, y))
            }
        }

        CaptureMode::Scrolling => {
            if let Some(scroll) = find_scrollable_at(regions, x, y) {
                return Some(scroll);
            }
            // Fallback to body/sub-region of topmost window so user can still scroll-capture any pane
            pick_region_at(regions, x, y, CaptureMode::AllInOne)
        }
    }
}

/// Finds the best scrollable region under `(x, y)` belonging to the topmost visible window.
pub fn find_scrollable_at<'a>(
    regions: &'a [DetectedRegion],
    x: i32,
    y: i32,
) -> Option<&'a DetectedRegion> {
    let top_z = regions
        .iter()
        .filter(|r| r.kind == RegionKind::Window && r.rect.contains(x, y))
        .map(|r| r.z_order)
        .min()?;

    regions
        .iter()
        .filter(|r| {
            r.z_order == top_z
                && (r.scrollable_v || r.scrollable_h)
                && r.rect.contains(x, y)
                && r.rect.width >= 120
                && r.rect.height >= 120
        })
        .min_by_key(|r| r.rect.area())
}

fn get_window_visual_rect(hwnd: HWND) -> RectI {
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        )
        .is_ok()
        {
            return RectI::from_ltrb(r.left, r.top, r.right, r.bottom);
        }
        if GetWindowRect(hwnd, &mut r).is_ok() {
            return RectI::from_ltrb(r.left, r.top, r.right, r.bottom);
        }
        RectI::default()
    }
}

fn get_client_screen_rect(hwnd: HWND) -> Option<RectI> {
    unsafe {
        let mut cr = RECT::default();
        if GetClientRect(hwnd, &mut cr).is_err() {
            return None;
        }
        let mut tl = POINT {
            x: cr.left,
            y: cr.top,
        };
        let mut br = POINT {
            x: cr.right,
            y: cr.bottom,
        };
        if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() {
            return None;
        }
        Some(RectI::from_ltrb(tl.x, tl.y, br.x, br.y))
    }
}

fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

fn get_class_name(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let len = GetClassNameW(hwnd, &mut buf);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}
