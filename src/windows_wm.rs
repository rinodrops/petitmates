#![cfg(target_os = "windows")]
#![allow(non_snake_case)]

//! Windows window manager: enumerates on-screen windows and maps them to
//! `Surface` values using the same logic as the macOS `wm.rs`.
//!
//! ## Coordinate system
//! Windows uses a top-left origin with Y increasing downward — identical to
//! the CG coordinate system used throughout the rest of the engine. No Y-flip
//! is required when converting between `ScreenInfo`/`WinInfo` values and
//! character positions.

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::behavior::{Side, Surface};
use crate::physics::PhysicsScreen;

// Re-export shared geometry from physics so call sites can use `windows_wm::WinInfo` etc.
pub use crate::physics::{WinInfo, find_win, surface_still_valid};

// ---- Filter constants ----

/// Minimum width (px) a window must have to be a Petit Mates surface.
const MIN_WIN_W: f64 = 300.0;

/// Minimum height (px) a window must have to be a Petit Mates surface.
const MIN_WIN_H: f64 = 150.0;

/// Fraction of screen/usable area above which a window is treated as
/// fullscreen and excluded.
const FULLSCREEN_FRAC: f64 = 0.95;

/// Snap tolerance (px): how close a character anchor must be to a surface
/// edge to register as "on" that surface.
#[allow(dead_code)]
const SNAP: f64 = 8.0;

// ---- Types ----

/// Primary-monitor geometry in Windows screen coordinates.
#[derive(Debug, Clone, Copy)]
pub struct ScreenInfo {
    pub width: f64,
    pub height: f64,
    /// Height of the taskbar (bottom inset of the usable work area).
    /// If the taskbar is at the top/side this may be 0; only bottom taskbar
    /// is fully supported in this release.
    pub taskbar_height: f64,
}

impl ScreenInfo {
    /// Y coordinate of the desktop floor (top of the taskbar) in screen
    /// coordinates. The character stands at this Y level.
    pub fn floor_y(&self) -> f64 {
        self.height - self.taskbar_height
    }

    /// Convert to the platform-independent view used by physics functions.
    pub fn physics_screen(&self) -> PhysicsScreen {
        PhysicsScreen { width: self.width, height: self.height, floor_y: self.floor_y() }
    }
}

// ---- Screen info ----

/// A stationary layered window can keep its old window DPI after a display
/// scale change. Read the effective DPI from its monitor on the UI thread.
pub fn window_dpi(hwnd: HWND) -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 && x > 0 {
            x
        } else {
            GetDpiForWindow(hwnd).max(96)
        }
    }
}

pub fn screen_info() -> ScreenInfo {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN) as f64;
        let h = GetSystemMetrics(SM_CYSCREEN) as f64;
        // Work area = screen minus taskbar.
        let mut wa = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0);
        // Assume taskbar is at the bottom. If the call failed (wa.bottom == 0),
        // fall back to a typical 40 px taskbar height so floor_y() stays valid.
        let taskbar_height = if wa.bottom > 0 {
            (h - wa.bottom as f64).max(0.0)
        } else {
            40.0
        };
        ScreenInfo { width: w, height: h, taskbar_height }
    }
}

// ---- Window enumeration ----

struct EnumCtx {
    my_pid: u32,
    // Raw pointer to the output buffer; valid for the duration of EnumWindows.
    wins: *mut Vec<WinInfo>,
    screen_w: f64,
    screen_h: f64,
    usable_h: f64,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lp as *mut EnumCtx) };
    let wins = unsafe { &mut *ctx.wins };

    if unsafe { IsWindowVisible(hwnd) } == 0 { return TRUE; }
    if unsafe { IsIconic(hwnd) } != 0 { return TRUE; }

    // Exclude our own process.
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == ctx.my_pid { return TRUE; }

    // Filter well-known system window classes.
    let mut cls = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) } as usize;
    let class = String::from_utf16_lossy(&cls[..n]);
    match class.as_str() {
        // Taskbar and shell components.
        "Shell_TrayWnd"
        | "Shell_SecondaryTrayWnd"
        | "Progman"
        | "WorkerW"
        | "DV2ControlHost"
        | "TaskListThumbnailWnd"
        | "MSTaskSwWClass"
        | "SysListView32"
        // Windows 11 system UI overlays.
        | "Shell_InputSwitchTopLevelWindow"
        | "MultitaskingViewFrame"
        | "TaskListOverlayWnd"
        | "NotifyIconOverflowWindow"
        | "XamlExplorerHostIslandWindow"
        | "TopLevelWindowForOverflowXamlIsland"
        | "ForegroundStaging"
        | "NativeHWNDHost" => return TRUE,
        _ => {}
    }
    // Windows 11 UWP / WinUI system windows (class name starts with known prefixes).
    if class.starts_with("Windows.UI.") || class.starts_with("Microsoft.UI.") {
        return TRUE;
    }

    // Skip tool windows (notification popups, HUDs, etc.).
    let exstyle = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if exstyle & WS_EX_TOOLWINDOW != 0 { return TRUE; }

    // Skip windows cloaked by DWM (e.g. UWP apps that are suspended/virtual-
    // desktoped but still return IsWindowVisible == TRUE).
    {
        let mut cloaked: u32 = 0;
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                &mut cloaked as *mut u32 as *mut _,
                std::mem::size_of::<u32>() as u32,
            );
        }
        if cloaked != 0 { return TRUE; }
    }

    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 { return TRUE; }
    let w = (r.right - r.left) as f64;
    let h = (r.bottom - r.top) as f64;

    if w < MIN_WIN_W || h < MIN_WIN_H { return TRUE; }

    // Exclude fullscreen / maximized windows.
    if w >= ctx.screen_w * FULLSCREEN_FRAC && h >= ctx.usable_h * FULLSCREEN_FRAC {
        return TRUE;
    }

    // Exclude windows that don't overlap the primary monitor rectangle.
    // This prevents characters from jumping to windows on secondary monitors.
    let x = r.left as f64;
    let y = r.top as f64;
    if x + w <= 0.0 || x >= ctx.screen_w || y + h <= 0.0 || y >= ctx.screen_h {
        return TRUE;
    }

    wins.push(WinInfo {
        id: hwnd as u32,
        x,
        y,
        w,
        h,
    });
    TRUE
}

/// Fills `buf` with visible, non-minimised, non-system windows that are valid
/// Petit Mates surface candidates.  The buffer is cleared before use so it
/// can be reused across ticks.
pub fn list_windows_into(buf: &mut Vec<WinInfo>, si: &ScreenInfo) {
    buf.clear();
    let buf_ptr: *mut Vec<WinInfo> = buf;
    let mut ctx = EnumCtx {
        my_pid: unsafe { GetCurrentProcessId() },
        wins: buf_ptr,
        screen_w: si.width,
        screen_h: si.height,
        usable_h: si.floor_y(),
    };
    unsafe { EnumWindows(Some(enum_proc), &mut ctx as *mut EnumCtx as LPARAM) };
}

/// Returns visible, non-minimised, non-system windows that are valid Petit
/// Mates surface candidates.
pub fn list_windows(si: &ScreenInfo) -> Vec<WinInfo> {
    let mut result = Vec::new();
    list_windows_into(&mut result, si);
    result
}

/// Returns current position and size of the given window HWND without a full
/// enumeration.  Returns `None` if the window no longer exists or is not
/// visible.
///
/// Used for per-tick host-window tracking so the character follows a dragged
/// window smoothly between full `list_windows_into` refreshes.
pub fn host_win_info(hwnd_id: u32) -> Option<WinInfo> {
    let hwnd = hwnd_id as HWND;
    if unsafe { IsWindow(hwnd) } == 0 { return None; }
    if unsafe { IsWindowVisible(hwnd) } == 0 { return None; }
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 { return None; }
    let w = (r.right - r.left) as f64;
    let h = (r.bottom - r.top) as f64;
    Some(WinInfo {
        id: hwnd_id,
        x: r.left as f64,
        y: r.top as f64,
        w,
        h,
    })
}

const WALL_DROP_SNAP: f64 = 60.0;

// ---- Surface detection ----

/// Given an anchor point in screen coordinates, return the best-matching
/// `Surface`. Priority: upper corners > window top > window walls > desktop
/// floor.
/// Used by the drag-and-drop handler (Phase 2).
#[allow(dead_code)]
pub fn find_surface_near(
    cx: f64,
    cy: f64,
    wins: &[WinInfo],
    si: &ScreenInfo,
) -> Option<Surface> {
    for win in wins {
        let on_left  = (cx - win.x).abs() < SNAP;
        let on_right = (cx - win.right()).abs() < SNAP;
        let on_top   = (cy - win.y).abs() < SNAP;
        let in_x = cx > win.x - SNAP && cx < win.right() + SNAP;
        let in_y = cy > win.y - SNAP && cy < win.bottom() + SNAP;

        if on_top && on_right {
            return Some(Surface::WindowUpperCorner { win_id: win.id, side: Side::Right });
        }
        if on_top && on_left {
            return Some(Surface::WindowUpperCorner { win_id: win.id, side: Side::Left });
        }
        if on_top && in_x {
            return Some(Surface::WindowTop { win_id: win.id, x_local: cx - win.x });
        }
        if on_right && in_y {
            return Some(Surface::WindowWall { win_id: win.id, side: Side::Right, y_local: cy - win.y });
        }
        if on_left && in_y {
            return Some(Surface::WindowWall { win_id: win.id, side: Side::Left, y_local: cy - win.y });
        }
    }

    if (cy - si.floor_y()).abs() < SNAP {
        return Some(Surface::Desktop { x: cx });
    }

    None
}

/// Surface finder for drag-release.
///
/// First tries the normal SNAP-based edge detection.  If that yields nothing,
/// falls back to a broader search: find the window whose top edge is closest
/// to `cy` among windows that contain `cx` in their horizontal range.  This
/// handles the common case where the user drops the character somewhere above
/// or inside a window rather than precisely on its edge.
///
/// `cy` should be the **foot** of the sprite (top-left Y + sprite height) so
/// that "dropping above a window" produces a `WindowTop` landing rather than
/// missing the window entirely.
pub fn find_surface_for_drop(
    cx: f64,
    cy: f64,
    wins: &[WinInfo],
    si: &ScreenInfo,
) -> Option<Surface> {
    // 1. Precise edge snap (same as normal tick landing).
    if let Some(s) = find_surface_near(cx, cy, wins, si) {
        return Some(s);
    }

    // 2. Wider wall proximity: nearest wall edge within WALL_DROP_SNAP.
    //    Checked before the window-top fallback so side walls take priority
    //    when the user explicitly drops near an edge.
    let mut best_wall: Option<(f64, Surface)> = None;
    for win in wins {
        let in_y = cy >= win.y && cy <= win.bottom();
        if !in_y { continue; }
        let dist_r = (cx - win.right()).abs();
        let dist_l = (cx - win.x).abs();
        if dist_r < WALL_DROP_SNAP && best_wall.as_ref().map_or(true, |(d, _)| dist_r < *d) {
            best_wall = Some((dist_r, Surface::WindowWall {
                win_id: win.id, side: Side::Right, y_local: cy - win.y,
            }));
        }
        if dist_l < WALL_DROP_SNAP && best_wall.as_ref().map_or(true, |(d, _)| dist_l < *d) {
            best_wall = Some((dist_l, Surface::WindowWall {
                win_id: win.id, side: Side::Left, y_local: cy - win.y,
            }));
        }
    }
    if let Some((_, s)) = best_wall {
        return Some(s);
    }

    // 3. Broad fallback: closest window top within the x-range of the sprite centre.
    //    We consider any window whose top is above cy (the foot) or at most
    //    300 px below it, so that "dropped slightly above" and "dropped inside"
    //    both resolve to that window's top edge.
    let best_win = wins.iter()
        .filter(|w| cx >= w.x - SNAP && cx <= w.right() + SNAP) // x-range
        .filter(|w| cy >= w.y - 300.0 && cy <= w.bottom() + SNAP) // y-range (foot near/inside window)
        .min_by(|a, b| {
            // Prefer the window whose top is closest to cy (foot of sprite).
            let da = (cy - a.y).abs();
            let db = (cy - b.y).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        });

    if let Some(win) = best_win {
        let x_local = (cx - win.x).clamp(0.0, win.w);
        return Some(Surface::WindowTop { win_id: win.id, x_local });
    }

    // 4. Desktop floor fallback.
    if cy >= si.floor_y() - 300.0 {
        return Some(Surface::Desktop { x: cx });
    }

    None
}

/// Like `find_surface_for_drop` but returns only what a drag-hover preview
/// should highlight (same logic, used during WM_MOUSEMOVE).
pub fn find_drop_surface(
    cx: f64,
    cy: f64,
    wins: &[WinInfo],
    si: &ScreenInfo,
) -> Option<Surface> {
    find_surface_for_drop(cx, cy, wins, si)
}

