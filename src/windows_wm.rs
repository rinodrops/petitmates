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
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::behavior::Surface;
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

// ---- Types ----

/// Work area in signed physical desktop coordinates. Keep the monitor bounds
/// separate so taskbars at the top or either side are respected too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenInfo {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl ScreenInfo {
    fn from_rect(r: RECT) -> Self {
        Self {
            left: r.left as f64,
            top: r.top as f64,
            width: (r.right - r.left) as f64,
            height: (r.bottom - r.top) as f64,
        }
    }

    pub fn floor_y(&self) -> f64 {
        self.top + self.height
    }

    pub fn physics_screen(&self) -> PhysicsScreen {
        PhysicsScreen {
            left: self.left,
            top: self.top,
            width: self.width,
            height: self.height,
            floor_y: self.floor_y(),
        }
    }

    pub fn overlaps(&self, w: &WinInfo) -> bool {
        w.x < self.left + self.width && w.right() > self.left && w.y < self.floor_y() && w.bottom() > self.top
    }
}

fn info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    (!monitor.is_null() && unsafe { GetMonitorInfoW(monitor, &mut mi) } != 0).then_some(mi)
}

fn work_area(monitor: HMONITOR) -> ScreenInfo {
    info(monitor)
        .map(|mi| ScreenInfo::from_rect(mi.rcWork))
        .unwrap_or_else(|| unsafe {
            ScreenInfo {
                left: 0.,
                top: 0.,
                width: GetSystemMetrics(SM_CXSCREEN).max(1) as f64,
                height: (GetSystemMetrics(SM_CYSCREEN) - 40).max(1) as f64,
            }
        })
}

pub fn screen_info() -> ScreenInfo {
    screen_at(POINT { x: 0, y: 0 })
}

pub fn screen_at(pt: POINT) -> ScreenInfo {
    work_area(unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) })
}

pub fn screen_for_rect(rect: &RECT) -> Option<ScreenInfo> {
    info(unsafe { MonitorFromRect(rect, MONITOR_DEFAULTTONULL) }).map(|mi| ScreenInfo::from_rect(mi.rcWork))
}

// Layered windows can retain their previous DPI until the next presentation.
fn monitor_dpi(monitor: HMONITOR, hwnd: HWND) -> u32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    unsafe {
        let (mut x, mut y) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 && x > 0 {
            x
        } else {
            GetDpiForWindow(hwnd).max(96)
        }
    }
}

pub fn window_dpi(hwnd: HWND) -> u32 {
    monitor_dpi(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }, hwnd)
}

pub fn dpi_at(pt: POINT, hwnd: HWND) -> u32 {
    monitor_dpi(unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }, hwnd)
}

// ---- Window enumeration ----

struct EnumCtx {
    my_pid: u32,
    // Raw pointer to the output buffer; valid for the duration of EnumWindows.
    wins: *mut Vec<WinInfo>,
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

    // Use the display with the largest overlap. A spanning window can be
    // wider than a display without covering its work area.
    let Some(screen) = screen_for_rect(&r) else { return TRUE };
    let x = r.left as f64;
    let y = r.top as f64;
    let visible_w = (r.right as f64).min(screen.left + screen.width) - x.max(screen.left);
    let visible_h = (r.bottom as f64).min(screen.floor_y()) - y.max(screen.top);
    if visible_w >= screen.width * FULLSCREEN_FRAC && visible_h >= screen.height * FULLSCREEN_FRAC {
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
pub fn list_windows_into(buf: &mut Vec<WinInfo>) {
    buf.clear();
    let buf_ptr: *mut Vec<WinInfo> = buf;
    let mut ctx = EnumCtx {
        my_pid: unsafe { GetCurrentProcessId() },
        wins: buf_ptr,
    };
    unsafe { EnumWindows(Some(enum_proc), &mut ctx as *mut EnumCtx as LPARAM) };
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

pub fn find_drop_surface(
    x: f64,
    y: f64,
    wins: &[WinInfo],
    si: &ScreenInfo,
    dpi: u32,
) -> Option<Surface> {
    let local = wins.iter().filter(|win| si.overlaps(win));
    crate::physics::drop_surface(x, y, local, si.floor_y(), f64::from(dpi) / 96.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::{Dir, State};
    use crate::physics;

    #[test]
    fn upper_floor_ignores_the_window_below_it() {
        let screen = ScreenInfo {
            left: 0.,
            top: -2532.,
            width: 4608.,
            height: 2436.,
        };
        let lower = WinInfo {
            id: 1,
            x: 300.,
            y: 50.,
            w: 800.,
            h: 400.,
        };
        let surface = find_drop_surface(700., -96., &[lower], &screen, 192).unwrap();
        assert!(matches!(surface, Surface::Desktop { x: 700. }));
        let ctx = physics::surface_context(
            &surface,
            120.,
            Dir::Right,
            600.,
            80.,
            600.,
            60.,
            &[],
            &screen.physics_screen(),
        );
        assert!(!ctx.1);
        let spanning = WinInfo { y: -270., ..lower };
        assert!(matches!(
            find_drop_surface(700., -270., &[spanning], &screen, 192),
            Some(Surface::WindowTop {
                win_id: 1,
                x_local: 400.
            })
        ));
    }

    #[test]
    fn left_display_preserves_signed_landing_and_spawn_coordinates() {
        let work = ScreenInfo {
            left: -1920.,
            top: 40.,
            width: 1920.,
            height: 1000.,
        };
        let screen = work.physics_screen();
        let mut pos = (-1060., 980.);
        let mut state = State::Falling {
            vx: 0.,
            vy: 12.,
            shocked: 0.,
        };
        let mut surface = Surface::Airborne;
        assert!(!physics::check_off_screen(
            &mut state,
            &mut surface,
            &mut pos,
            &screen,
            (120., 60.),
            work.top,
        ));
        let hit = physics::check_landing(&state, 970., pos, &screen, &[], 120., (120., 60.)).unwrap();
        assert!(matches!(hit.new_surface, Surface::Desktop { x: -1000. }));
        assert_eq!(hit.surface_y, 1040.);
        assert_eq!(screen.clamp_center(-2000., 60.), -1860.);
        assert_eq!(screen.clamp_center(0., 60.), -60.);
        let (x, y) = physics::startup_drop(&screen, 120., work.top);
        assert!((-1920. ..-120.).contains(&x));
        assert_eq!(y, 40.);
    }
}
