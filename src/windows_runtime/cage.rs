//! The Win32 cage owns a layered window. Resident physics stays in cage-logical pixels.
use super::*;
mod desktop;
mod wallpaper;
use vivarium::wallpaper::{Mode, Scenery};
use vivarium::ZOrder;
use crate::vivarium::{
    Affiliation,
    transfer::{Destination, Transfer},
};
// WindowFromPoint sends WM_NCHITTEST synchronously. Ignore the held sprite
// only while probing the window beneath it, including after Ctrl is released.
thread_local! {
    static PICK_THROUGH: std::cell::Cell<HWND> = const { std::cell::Cell::new(ptr::null_mut()) };
}
pub(super) fn ignoring_pet(hwnd: HWND) -> bool {
    PICK_THROUGH.with(|w| w.get() == hwnd)
}

use crate::vivarium::drag::{Presented, ResidentDrag, ResidentPose};
use crate::vivarium::{self, Framebuffer, LayoutLoader, LookConfig, VivariumConfig, habitat};
pub(super) const ENTER: usize = 8;
pub(super) const LEAVE: usize = 9;
const CLASS: &str = "PetitMatesVivarium";
// Nonzero window user data distinguishes a native glass drag from a resident drag.
const GLASS_MOVED: isize = 2;

pub(super) struct Occupant {
    x: f64,
    y: f64,
    pub(super) behavior: habitat::Resident,
}

struct Layers {
    presented: Option<Presented>,
    back: Framebuffer,
    glass: Scenery,
    shelter: Option<Framebuffer>,
    front: Option<Framebuffer>,
    frame: Framebuffer,
    bitmap: Option<LayeredBitmap>,
}

mod resize;
mod editor;
mod glass;
use glass::{GlassGrab, Preview};

pub(super) struct Cage {
    pub(super) wallpaper: Mode,
    choices: Vec<String>,
    cycle: vivarium::cycle::Cycle,
    editor: Option<editor::Editor>,
    glass_grab: Option<GlassGrab>,
    glass_preview: Option<Preview>,
    // A straddling cage must retain the scale chosen at mouse-up.
    drop_point: Option<POINT>,
    resize: Option<resize::Resize>,
    transfer: Option<Transfer>,
    transfer_start: (i32, i32),
    residents: ResidentDrag,
    hwnd: HWND,
    desktop: Option<desktop::Desktop>,
    next_shell_check: Instant,
    pub(super) cfg: VivariumConfig,
    layout: LayoutLoader,
    look: LookConfig,
    layers: Option<Layers>,
    pub(super) last_draw: Option<Instant>,
    hover: vivarium::hover::HoverFade,
    #[cfg(test)]
    uploads: usize,
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let editing = || APP.with(|cell| {
            let Ok(state) = cell.try_borrow() else { return false };
            state.as_ref().and_then(|app| app.cage.as_ref()).is_some_and(Cage::editing)
        });
        match msg {
            WM_NCHITTEST if editing() => HTCLIENT as isize,
            WM_SETCURSOR if editing() => {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_ARROW));
                1
            }
            WM_RBUTTONDOWN | WM_NCRBUTTONDOWN if editing() => 0,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_CAPTURECHANGED | WM_CANCELMODE
                if editing() => {
                if msg != WM_MOUSEMOVE || GetCapture() == hwnd {
                    let grab = APP.with(|cell| {
                        let mut b = cell.borrow_mut();
                        b.as_mut().and_then(|a| a.cage.as_mut()).is_some_and(|c| c.editor_input(msg, lp))
                    });
                    if grab {
                        SetCapture(hwnd);
                    }
                    if matches!(msg, WM_LBUTTONUP | WM_CANCELMODE) && GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                }
                0
            }
            WM_NCHITTEST if PICK_THROUGH.with(|w| !w.get().is_null()) => HTCLIENT as LRESULT,
            WM_NCHITTEST if GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let mut pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
                let screen = pt;
                ScreenToClient(hwnd, &mut pt);
                let target = APP.with(|cell| {
                    let Ok(state) = cell.try_borrow() else { return HTCLIENT as i32 };
                    let Some(c) = state.as_ref().and_then(|app| app.cage.as_ref()) else { return HTTRANSPARENT };
                    if c.desktop.as_ref().is_some_and(|d| !d.empty_at(screen)) {
                        return HTTRANSPARENT;
                    }
                    let point = c.wallpaper.local((pt.x, pt.y));
                    if !c.wallpaper.contains(point) {
                        return HTTRANSPARENT;
                    }
                    if c.wallpaper.active() || vivarium::cycle::Cycle::on_switch(&c.cfg, point)
                        || c.pick(point).is_some()
                    { HTCLIENT as i32 } else { HTCAPTION as i32 }
                });
                target as isize
            }
            WM_SETCURSOR if GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let (edge, held) = APP
                    .with(|cell| {
                        let state = cell.try_borrow().ok()?;
                        let c = state.as_ref()?.cage.as_ref()?;
                        Some(if let Some(r) = c.resize {
                            (r.edge, r.moved)
                        } else if let Some(t) = c.transfer {
                            (0, t.moved)
                        } else if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 {
                            (0, GetWindowLongPtrW(hwnd, GWLP_USERDATA) == GLASS_MOVED)
                        } else {
                            (c.edge(pt), false)
                        })
                    })
                    .unwrap_or_default();
                pointer::set(edge, held);
                1
            }
            WM_NCLBUTTONDOWN if wp == HTCAPTION as usize && GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let start = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                let action = APP.with(|cell| {
                    let mut state = cell.try_borrow_mut().ok()?;
                    let c = state.as_mut()?.cage.as_mut()?;
                    if c.wallpaper.active() { return None; }
                    let edge = c.start_resize(start);
                    c.glass_grab = edge.is_none().then(|| GlassGrab::new(start, c.rect()));
                    Some((edge, c.cfg.z_order))
                });
                let Some((resize, level)) = action else { return 0 };
                if let Some(edge) = resize {
                    SetCapture(hwnd);
                    pointer::set(edge, false);
                    return 0;
                }
                if level == ZOrder::Normal {
                    // A stationary press need not enter the native move loop.
                    SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                }
                let result = DefWindowProcW(hwnd, msg, wp, lp);
                // Windows can keep the foreground app above a non-activating
                // tool window. Activate only once the native loop has returned.
                if level == ZOrder::Normal && GetForegroundWindow() != hwnd {
                    SetForegroundWindow(hwnd);
                }
                APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    if let Some(c) = state.as_mut().and_then(|app| app.cage.as_mut()) {
                        c.glass_grab = None;
                        c.glass_preview = None;
                        c.last_draw = None;
                    }
                });
                result
            }
            WM_RBUTTONDOWN | WM_NCRBUTTONDOWN
                if GetAsyncKeyState(VK_CONTROL as i32) < 0
                    && (msg == WM_RBUTTONDOWN || wp == HTCAPTION as usize) =>
            {
                let mut point = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
                if msg == WM_NCRBUTTONDOWN {
                    ScreenToClient(hwnd, &mut point);
                }
                let target = APP.with(|cell| {
                    let state = cell.borrow();
                    let c = state.as_ref()?.cage.as_ref()?;
                    c.pick(c.wallpaper.local((point.x, point.y)))
                });
                if let Some(id) = target {
                    super::pet_menu::individual(hwnd, id as HWND, true);
                } else {
                    super::pet_menu::glass(hwnd);
                }
                0
            }
            WM_LBUTTONDOWN if GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let pt = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                if APP.with(|cell| {
                    cell.try_borrow_mut().ok()?.as_mut()?.cage.as_mut()
                        .map(|c| c.cycle.select(&c.cfg, c.wallpaper.local(pt)))
                }) == Some(true) {
                    return 0;
                }
                let started = APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return false;
                    };
                    let Some(c) = state.as_mut().and_then(|app| app.cage.as_mut()) else {
                        return false;
                    };
                    let local = c.wallpaper.local(pt);
                    let Some(id) = c.pick(local) else { return false };
                    if !c.residents.begin(id, local) {
                        return false;
                    }
                    let anchor = c.residents.grab_anchor().unwrap();
                    let mut start = POINT { x: pt.0, y: pt.1 };
                    ClientToScreen(hwnd, &mut start);
                    c.transfer_start = (start.x, start.y);
                    c.transfer = Some(Transfer::new(id, Affiliation::Vivarium, anchor));
                    true
                });
                if started {
                    SetCapture(hwnd);
                } else {
                    return SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        HTCAPTION as usize,
                        GetMessagePos() as isize,
                    );
                }
                0
            }
            WM_MOUSEMOVE | WM_LBUTTONUP
                if GetCapture() == hwnd && GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 =>
            {
                let mut pt = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                ClientToScreen(hwnd, &mut pt);
                APP.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(app) = state.as_mut() {
                            if let Some(c) = app.cage.as_mut().filter(|c| c.resize.is_some()) {
                                if GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
                                    c.restore(&mut app.chars);
                                } else {
                                    c.preview_resize(pt);
                                    if msg == WM_LBUTTONUP {
                                        c.finish_resize(&mut app.chars, true);
                                    }
                                }
                            } else {
                                drag(app, hwnd, pt, msg == WM_LBUTTONUP);
                            }
                        }
                    }
                });
                if msg == WM_LBUTTONUP { ReleaseCapture(); }
                0
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                APP.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(app) = state.as_mut() {
                            if let Some(c) = app.cage.as_mut() {
                                c.finish_resize(&mut app.chars, false);
                            }
                            cancel(app, hwnd);
                        }
                    }
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_MOVING => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, GLASS_MOVED);
                APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    let Some(c) = state.as_mut().and_then(|app| app.cage.as_mut()) else { return };
                    let proposed = &mut *(lp as *mut RECT);
                    let mut pt = POINT { x: 0, y: 0 };
                    if let Some(grab) = c.glass_grab.filter(|_| GetCursorPos(&mut pt) != 0) {
                        // The monitor containing most of the window can change
                        // just because we resized it. Only the grip selects DPI.
                        *proposed = grab.frame_at(pt, c.cfg.point_size(), |point| windows_wm::dpi_at(point, hwnd));
                        c.drop_point = Some(pt);
                        let current = c.rect();
                        let (w, h) = (proposed.right - proposed.left, proposed.bottom - proposed.top);
                        if (w, h) != (current.right - current.left, current.bottom - current.top) {
                            // The native move loop can apply position alone.
                            SetWindowPos(hwnd, ptr::null_mut(), proposed.left, proposed.top, w, h,
                                SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                        if let Some(preview) = &mut c.glass_preview {
                            preview.present(hwnd, c.desktop.as_ref(), *proposed);
                        }
                    }
                    if let Some(d) = &c.desktop {
                        d.move_to(proposed);
                    }
                });
                1
            }
            WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => {
                let entered = (msg == WM_ENTERSIZEMOVE) as isize;
                let did_move = SetWindowLongPtrW(hwnd, GWLP_USERDATA, entered) == GLASS_MOVED;
                APP.with(|cell| {
                    let Ok(state) = cell.try_borrow() else { return };
                    let Some(c) = state.as_ref().and_then(|app| app.cage.as_ref()) else { return };
                    if c.cfg.z_order == ZOrder::Normal && msg == WM_EXITSIZEMOVE && did_move {
                        // Activating during the native move loop can cancel the drag.
                        SetForegroundWindow(hwnd);
                    } else if let Some(d) = &c.desktop {
                        d.order_input(hwnd);
                    }
                });
                if msg == WM_EXITSIZEMOVE && did_move {
                    let mut r: RECT = mem::zeroed();
                    if GetWindowRect(hwnd, &mut r) != 0 {
                        crate::user_config::write_vivarium_origin(r.left as f64, r.top as f64);
                    }
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_DISPLAYCHANGE => {
                // Explorer may move the desktop's parent origin while a
                // stationary cage retains its screen coordinates.
                APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    let Some(app) = state.as_mut() else { return };
                    app.win_cache.ticks_until_refresh = 0;
                    if let Some(c) = &mut app.cage {
                        c.last_draw = None;
                        c.next_shell_check = Instant::now();
                        c.drop_point = None;
                    }
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // WM_MOVING already supplied device pixels. Accept that pending
            // size so the native loop won't multiply it by the DPI ratio again.
            WM_GETDPISCALEDSIZE if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == GLASS_MOVED => 1,
            WM_DPICHANGED => {
                // A native move owns the frame. During a resize or pet
                // capture keep one coordinate system through mouse-up.
                let r = *(lp as *const RECT);
                let apply = APP.with(|cell| {
                    let Ok(state) = cell.try_borrow() else { return false };
                    let Some(c) = state.as_ref().and_then(|app| app.cage.as_ref()) else { return true };
                    !c.wallpaper.active() && c.resize.is_none() && c.transfer.is_none() && c.glass_grab.is_none()
                        && c.drop_point.is_none()
                });
                if apply {
                    SetWindowPos(hwnd, ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE);
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Cage {
    pub(super) fn open() -> Option<Self> {
        let mut cfg = crate::user_config::load().vivarium;
        cfg.clamp();
        let layout = vivarium::library::Library::load_active(&mut cfg).unwrap_or_else(|e| {
            eprintln!("Cannot load saved cage: {e}");
            LayoutLoader::load(cfg.habitat)
        });
        let mut cage = Self::create(cfg, layout, vivarium::LookLoader::load().current)?;
        cage.wallpaper = Mode::load();
        cage.refresh_wallpaper();
        Some(cage)
    }

    fn create(cfg: VivariumConfig, layout: LayoutLoader, look: LookConfig) -> Option<Self> {
        let class = to_wide(CLASS);
        let hwnd = unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                ..mem::zeroed()
            };
            RegisterClassW(&wc);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                to_wide("Petit Mates Vivarium").as_ptr(),
                WS_POPUP,
                cfg.origin_x.unwrap_or(24.) as i32,
                cfg.origin_y.unwrap_or(64.) as i32,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        let desktop = if cfg.enabled && cfg.z_order == ZOrder::Desktop { desktop::Desktop::open() } else { None };
        unsafe {
            if let Some(d) = &desktop {
                SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA);
                d.order_input(hwnd);
            } else {
                let z = match cfg.z_order {
                    ZOrder::Front => HWND_TOPMOST,
                    ZOrder::Normal => HWND_TOP,
                    ZOrder::Desktop => HWND_BOTTOM,
                };
                SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }

            if cfg.enabled {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Some(Self {
            wallpaper: Mode::default(),
            choices: Vec::new(),
            editor: None,
            cycle: Default::default(),
            glass_grab: None,
            glass_preview: None,
            drop_point: None,
            resize: None,
            transfer: None,
            transfer_start: (0, 0),
            residents: ResidentDrag::default(),
            hwnd,
            desktop,
            next_shell_check: Instant::now(),
            cfg,
            layout,
            look,
            #[cfg(test)]
            uploads: 0,
            layers: None,
            last_draw: None,
            hover: Default::default(),
        })
    }

    pub(super) fn begin_desktop(&mut self, hwnd: HWND, pt: POINT, anchor: (f64, f64)) {
        // Keep the original pose and grab offset even with hidden glass.
        self.transfer_start = (pt.x, pt.y);
        self.transfer = Some(Transfer::new(hwnd as usize, Affiliation::Desktop, anchor));
    }
    pub(super) fn carrying(&self, hwnd: HWND) -> bool {
        self.transfer
            .is_some_and(|t| t.moved && t.id == hwnd as usize)
    }
    fn owner(&self, t: Transfer) -> HWND {
        if t.source == Affiliation::Desktop {
            t.id as HWND
        } else {
            self.hwnd
        }
    }
    fn pick(&self, pt: (i32, i32)) -> Option<usize> {
        let layers = self.layers.as_ref()?;
        self.residents.pick(pt, layers.front.as_ref(), layers.shelter.as_ref())
    }

    pub(super) fn restore(&mut self, chars: &mut [CharState]) {
        if self.resize.is_some() {
            self.finish_resize(chars, false);
            unsafe {
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
            }
        }
        let Some(t) = self.transfer.take() else {
            return;
        };
        self.residents.cancel();
        unsafe {
            if GetCapture() == self.owner(t) {
                ReleaseCapture();
            }
        }
        if let Some(ch) = chars.iter_mut().find(|ch| ch.hwnd as usize == t.id) {
            ch.drag_offset = None;
            ch.drag_moved = false;
            ch.snap_highlight = false;
            if let Some((state, surface, pos)) = ch.drag_origin.take() {
                ch.anim_state = state;
                ch.surface = surface;
                ch.char_pos = pos;
            } else if ch.occupant.is_some() {
                unsafe {
                    ShowWindow(ch.hwnd, SW_HIDE);
                }
                ch.visible = false;
            }
        }
    }

    fn update_hover(&mut self, now: Instant, chars: &[CharState]) {
        let hwnd = self.hwnd;
        let busy = self.editor.is_some()
            || self.resize.is_some()
            || self.transfer.is_some()
            || self.glass_grab.is_some()
            || self.residents.captured().is_some()
            || chars.iter().any(|ch| ch.drag_offset.is_some())
            || unsafe {
                GetAsyncKeyState(VK_CONTROL as i32) < 0 || GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0
            };
        self.hover.update(now, &self.cfg, busy, || unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            let mut rect: RECT = mem::zeroed();
            if IsWindowVisible(hwnd) == 0
                || GetCursorPos(&mut pt) == 0
                || GetWindowRect(hwnd, &mut rect) == 0
                || PtInRect(&rect, pt) == 0
            {
                return false;
            }
            // WS_EX_TRANSPARENT makes WindowFromPoint report the click target.
            // A child control belongs to the z-order of its top-level window.
            let hit = GetAncestor(WindowFromPoint(pt), GA_ROOT);
            if hit == hwnd || hit.is_null() {
                return true;
            }
            let mut above = hwnd;
            // Bound traversal in case windows are reordered during the query.
            for _ in 0..512 {
                above = GetWindow(above, GW_HWNDPREV);
                if above.is_null() {
                    return true;
                }
                if above == hit {
                    return false;
                }
            }
            false
        });
    }

    fn hover_alpha(&self) -> u8 {
        (self.hover.opacity() * 255.0).round() as u8
    }

    fn rect(&self) -> RECT {
        unsafe {
            let mut r = mem::zeroed();
            GetWindowRect(self.hwnd, &mut r);
            r
        }
    }

    pub(super) fn foot(&mut self, species: &str) -> Option<(f64, f64)> {
        self.layout.menu_foot(&self.cfg, species)
    }
    pub(super) fn visible(&self) -> bool {
        self.cfg.enabled
    }
    pub(super) fn toggle(&mut self, chars: &mut [CharState]) {
        self.restore(chars);
        self.cfg.enabled = !self.cfg.enabled;
        self.hover = Default::default();
        unsafe {
            let visibility = if self.cfg.enabled { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | visibility;
            SetWindowPos(self.hwnd, ptr::null_mut(), 0, 0, 0, 0, flags);
            if let Some(d) = self.desktop.as_ref().filter(|d| d.attached()) {
                SetWindowPos(d.visual, ptr::null_mut(), 0, 0, 0, 0, flags);
            }
        }
        self.last_draw = None;
    }
    /// Reconcile the input window with the raster size. Resizing the
    /// backing bitmap alone never invalidates the logical walking surface.
    fn refresh_geometry(&mut self) -> bool {
        if self.wallpaper.active() { return false; }
        if self.resize.is_some() || self.transfer.is_some() || self.glass_grab.is_some() {
            return false;
        }
        let frame = self.rect();
        let missing = windows_wm::screen_for_rect(&frame).is_none();
        self.drop_point = self.drop_point.filter(|&pt| !missing && unsafe { PtInRect(&frame, pt) != 0 });
        let dpi = if missing {
            windows_wm::dpi_at(POINT { x: 0, y: 0 }, self.hwnd)
        } else if let Some(pt) = self.drop_point {
            windows_wm::dpi_at(pt, self.hwnd)
        } else {
            windows_wm::window_dpi(self.hwnd)
        };
        let scale = dpi as f64 / 96.;
        if self.cfg.backing_scale != scale {
            self.cfg.backing_scale = scale;
            self.layers = None;
        }
        let (width, height) = self.cfg.pixel_size();
        let (w, h) = (width as i32, height as i32);
        if !missing && (frame.right - frame.left, frame.bottom - frame.top) == (w, h) {
            return false;
        }
        // Recover an unplugged display locally. Only an explicit user drag
        // persists the origin, never a topology or DPI notification.
        let mut x = frame.left;
        let mut y = frame.top;
        if missing {
            let work = windows_wm::screen_info();
            x = work.left as i32 + 24;
            y = work.top as i32 + 64;
        }
        unsafe {
            SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        true
    }

    pub(super) fn tick(&mut self, chars: &mut [CharState], ja: bool) {
        if self.resize.is_some()
            && unsafe { GetCapture() != self.hwnd || GetAsyncKeyState(VK_ESCAPE as i32) < 0 }
        {
            self.restore(chars);
        }
        if self.transfer.is_some_and(|t| unsafe {
            GetCapture() != self.owner(t) || GetAsyncKeyState(VK_ESCAPE as i32) < 0
        }) {
            self.restore(chars);
        }
        if !self.cfg.enabled {
            return;
        }
        if self.editor.is_none() && self.resize.is_none() && self.transfer.is_none() && self.glass_grab.is_none() {
            self.refresh_wallpaper();
        }
        if self.glass_preview.is_some() {
            pointer::set(0, true);
            return;
        }
        let now = Instant::now();
        let dt = self
            .last_draw
            .map_or(0., |last| now.duration_since(last).as_secs_f64());
        // Sample before the 12 Hz cage limiter so a modifier or a fade also
        // updates a completely still cage. Keep the baked layers intact.
        let previous = self.hover_alpha();
        self.update_hover(now, chars);
        let alpha = self.hover_alpha();
        let opacity_changed = alpha != previous;
        // Four-frame slide poses can pass between ordinary 12 Hz draws.
        // Let the configured timer drive active grips, keeping idle cages capped.
        if !opacity_changed && self.last_draw.is_some() && dt < 1. / 12.
            && (self.editor.is_some() || !chars.iter().any(|ch| {
                self.residents.captured() != Some(ch.hwnd as usize)
                    && ch.occupant.as_ref().is_some_and(|o| o.behavior.on_climbing_face())
            }))
        {
            return;
        }
        self.wallpaper.queue(crate::user_config::take_zoom(), None);
        if self.resize.is_none() && self.transfer.is_none() && self.glass_grab.is_none()
            && self.editor.is_none() && self.residents.captured().is_none() && self.wallpaper.pending()
        {
            let mut rect: RECT = unsafe { mem::zeroed() };
            if unsafe { GetWindowRect(self.hwnd, &mut rect) } != 0 && self.wallpaper.apply_pending(&mut self.cfg) {
                self.set_presentation((rect.left as f64, rect.top as f64));
            }
        }
        // A suspended window has no animation debt on resume.
        let dt = if dt > 0.3 { 0. } else { dt };
        let mut repaint = opacity_changed || self.last_draw.is_none();
        self.last_draw = Some(now);
        unsafe {
            if self.editor.is_none() && self.cfg.z_order == ZOrder::Desktop && now >= self.next_shell_check {
                self.next_shell_check = now + std::time::Duration::from_secs(1);
                if self.desktop.as_ref().is_none_or(|d| !d.attached()) {
                    // Explorer may have restarted. Reset layered attributes so the
                    // fallback popup can draw its own pixels until the shell returns.
                    repaint = true;
                    self.desktop = None;
                    let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
                    SetWindowLongW(self.hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED as i32));
                    SetWindowLongW(self.hwnd, GWL_EXSTYLE, style);
                    self.desktop = desktop::Desktop::open();
                    if self.desktop.is_some() {
                        SetLayeredWindowAttributes(self.hwnd, 0, 1, LWA_ALPHA);
                    } else {
                        SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
                    }
                }
            }
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            if let Some(d) = &self.desktop { d.order_input(self.hwnd); }
            let mut cursor = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
            let interactive = self.editor.is_some() || self.resize.is_some()
                || (ctrl
                    && self
                        .desktop
                        .as_ref()
                        .is_none_or(|d| PtInRect(&self.rect(), cursor) != 0 && d.empty_at(cursor)))
                || self.residents.captured().is_some()
                || GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) != 0;
            if interactive == (style & WS_EX_TRANSPARENT != 0) {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style ^ WS_EX_TRANSPARENT) as i32);
            }
        }
        repaint |= self.refresh_geometry();
        let dpi = self.cfg.backing_scale;
        let rect = self.rect();
        let mut frame_cfg = self.cfg.clone();
        let cfg = &mut frame_cfg;
        let moving_cage = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) != 0 };
        let mut point = POINT { x: 0, y: 0 };
        let over = unsafe {
            self.editor.is_none() && !moving_cage && GetAsyncKeyState(VK_CONTROL as i32) < 0 && GetCapture().is_null()
                && GetCursorPos(&mut point) != 0 && WindowFromPoint(point) == self.hwnd
        };
        let pointer = over.then(|| {
            unsafe { ScreenToClient(self.hwnd, &mut point); }
            self.wallpaper.local((point.x, point.y))
        });
        let lit = self.cycle.lamps_on();
        repaint |= self.cycle.update(cfg, over, ja);
        if lit != self.cycle.lamps_on() {
            self.layers = None;
        }
        let pointer = pointer.filter(|&p| !vivarium::cycle::Cycle::on_switch(cfg, p));
        let inner = vivarium::inner_rect(cfg.logical_w, cfg.logical_h);
        let cage = if let Some(e) = &mut self.editor {
            if !e.dirty && !repaint && self.layers.is_some() {
                return;
            }
            e.session.refresh(&self.layout.parts);
            vivarium::library::apply_background(cfg, &e.session.draft);
            e.dirty = false;
            self.layers = None;
            e.session.scene()
        } else {
            vivarium::library::apply_background(cfg, &self.layout.current);
            self.layout.cage(inner)
        };
        let layers = self.layers.get_or_insert_with(|| {
            let (mut back, glass) = match &mut self.editor {
                Some(e) => {
                    let (back, glass) = e.session.layers(cfg, &self.look);
                    (back, Scenery::Glass(glass))
                }
                None => Scenery::bake(cfg, self.wallpaper.fit, &self.look, &cage, &self.layout),
            };
            let lit = self.editor.as_ref().map_or_else(|| self.cycle.lamps_on(), |e| !e.session.night);
            let (props, shelter, front) =
                vivarium::bake_prop_layers(cfg, &cage, &self.layout.parts, lit);
            vivarium::over_layer(&mut back, &props);
            if let Some(e) = &self.editor {
                e.session.paint_thermal(&mut back, cfg, &self.layout.parts);
            }
            // Windows hit-tests layered windows by alpha. Keep clear glass
            // pickable under Ctrl; WS_EX_TRANSPARENT handles ordinary clicks.
            for pixel in back.rgba.chunks_exact_mut(4) {
                pixel[3] = pixel[3].max(1);
            }
            Layers {
                presented: None,
                frame: props,
                bitmap: None,
                back,
                glass,
                shelter,
                front,
            }
        });
        let sx = layers.back.w as f64 / cfg.logical_w as f64;
        let sy = layers.back.h as f64 / cfg.logical_h as f64;
        let daylight = self.cycle.daylight();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let mut poses = Vec::new();
        let mut rng = rand::rng();
        for ch in chars.iter_mut() {
            let Some(occ) = &mut ch.occupant else {
                continue;
            };
            if self.editor.is_none() && self.residents.captured() != Some(ch.hwnd as usize) {
                occ.behavior.effects = ch.behavior_engine.vivarium_effects();
                occ.behavior.dragon_motion(ch.species == "bearded_dragon" && ch.assets.dragon_motion);
                occ.behavior.turtle_motion(ch.species == "pond_turtle" && ch.assets.turtle_motion);
                occ.behavior.distance_driven = ch.assets.animations.get("walk").is_some_and(crate::manifest::AnimationDef::distance_driven);
                occ.behavior.tick(
                    ch.species,
                    &cage,
                    &mut occ.x,
                    &mut occ.y,
                    &mut ch.facing,
                    dt,
                    daylight,
                    &mut rng,
                );
                let ready = ch.assets.gestures
                    && occ.behavior.gesture_ready(ch.species, &cage, occ.x, occ.y, daylight);
                if ready && ch.assets.dragon_motion {
                    ch.gesture.prepare_alert(true, occ.behavior.resting_pose());
                }
                ch.gesture.advance(ch.species, crate::gesture::Scene::Cage, ch.facing, dt,
                    ready, 0.5 + occ.behavior.effects.curiosity);
            } else {
                ch.gesture.cancel();
            }
            let sr = ch.gesture.sprite(crate::gesture::Scene::Cage, ch.facing)
                .unwrap_or_else(|| occ.behavior.sprite(ch.facing, ch.assets.animations.get("walk")));
            let assets = &ch.assets;
            let (nw, nh) = assets.cage.native_size(&sr.name);
            let (dw, dh) = vivarium::mate_dest_size(
                nw,
                nh,
                habitat::body_size(ch.species),
                assets.canonical_width,
                cfg.display_scale,
                dpi,
            );
            let angle = occ.behavior.walking_angle(&cage, occ.x);
            let Some((w, h, pixels, fx, fy)) =
                assets.cage.cage_rgba(&sr.name, sr.mirror, dw, dh, angle)
            else {
                continue;
            };
            let foot = occ
                .behavior
                .drawing_foot(&cage, occ.x, occ.y, ch.facing, time);
            let offset = sr.foot_offset(&assets.feet, nw, dw as f64);
            let fx = occ.behavior.grip_x(dw, sr.mirror).unwrap_or(fx);
            let (fx, fy) = (fx + offset * angle.rad().cos(), fy + offset * angle.rad().sin());
            let x = (occ.x * sx - fx).round() as i32;
            let y = (foot * sy - fy).round() as i32;
            poses.push(ResidentPose {
                id: ch.hwnd as usize,
                x,
                y,
                w,
                h,
                rgba: pixels,
                behind: occ.behavior.behind_shelter(),
                pivot: (fx, fy),
                foot_x: occ.x,
            });
        }
        let mut poses =
            self.residents
                .frame(poses, pointer, layers.front.as_ref(), layers.shelter.as_ref());
        let light = if let Some(r) = self.resize {
            pointer::set(r.edge, r.moved);
            DragLight::Resize(r.edge, r.moved)
        } else if moving_cage {
            let moved = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) } == GLASS_MOVED;
            pointer::set(0, moved);
            if moved { DragLight::Held } else { DragLight::Hover }
        } else if over && !self.wallpaper.active() && self.residents.hover.is_none() && self.residents.captured().is_none() {
            let edge = vivarium::hit_resize_edges(
                point.x as f64 / dpi,
                point.y as f64 / dpi,
                (rect.right - rect.left) as f64 / dpi,
                (rect.bottom - rect.top) as f64 / dpi,
                false,
            );
            pointer::set(edge, false);
            if edge == 0 {
                DragLight::Hover
            } else {
                DragLight::Resize(edge, false)
            }
        } else {
            DragLight::Off
        };
        if self.residents.hover.is_some() || self.residents.captured().is_some() {
            pointer::set(0, self.transfer.is_some_and(|t| t.moved));
        }
        if let Some(t) = self.transfer.filter(|t| t.moved) {
            if !t.inside() {
                poses.retain(|p| p.id != t.id);
            }
            if let Some(ch) = chars.iter().find(|ch| ch.hwnd as usize == t.id) {
                let sr = sprite_for_state(&State::Grabbed, ch.facing, &ch.assets.animations);
                if let Some(mut p) = t.incoming(
                    cfg,
                    ch.species,
                    &ch.assets.cage,
                    ch.assets.canonical_width,
                    &sr.name,
                    sr.mirror,
                ) {
                    self.residents.light_pose(&mut p, DragLight::Held);
                    poses.push(p);
                }
            }
        }
        // Hit testing, simulation and shell maintenance still run on every tick.
        // Animated water and drop guides depend on more than the sprite poses.
        let origin = (rect.left, rect.top);
        let reusable = self.transfer.is_none() && self.resize.is_none() && self.editor.is_none();
        if reusable && cage.water_alpha == 0 && !repaint && layers.presented.as_ref()
            .is_some_and(|frame| frame.matches(origin, light, &poses))
        {
            return;
        }
        use vivarium::damage::{Rect, changes};
        let old = layers.presented.take();
        let previous = old.as_ref().filter(|p| {
            reusable && !repaint && p.origin == origin && p.light == light && light == DragLight::Off
        });
        let mut regions = changes(previous, &poses, &cage, &layers.back, (sx, sy));
        if regions.is_empty() {
            layers.presented = old;
            return;
        }
        let mates = poses.iter().map(ResidentPose::blit).collect::<Vec<_>>();
        let fb = &mut layers.frame;
        for &clip in &regions {
            vivarium::compose_into(
                fb,
                cfg,
                &self.look,
                &layers.back,
                layers.glass.glass(),
                layers.shelter.as_ref(),
                layers.front.as_ref(),
                &cage,
                &mates,
                time,
                light,
                clip,
            );
            // The inspector previews its own lighting without changing the live cycle.
            if self.editor.is_none() {
                self.cycle.finish(fb, clip);
            }
        }
        if let Some(e) = &self.editor {
            e.session.outline(fb, cfg, &self.layout.parts);
        }
        if let Some(t) = self.transfer {
            t.mark_foothold(fb, cfg);
        }
        let fb = layers.glass.update(fb, &self.cycle, &mut regions);
        let (left, top) = if let Some(r) = self.resize {
            let w = (r.size.0 as f64 * r.scale).round() as u32;
            let h = (r.size.1 as f64 * r.scale).round() as u32;
            if (fb.w, fb.h) != (w, h) {
                fb.rgba = vivarium::scale_rgba_triangle(&fb.rgba, fb.w, fb.h, w, h);
                (fb.w, fb.h) = (w, h);
                regions = vec![Rect::full(fb)];
            }
            if self.desktop.is_some() {
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        ptr::null_mut(),
                        r.origin.0,
                        r.origin.1,
                        w as i32,
                        h as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            r.origin
        } else {
            origin
        };
        let dst = self.desktop.as_ref().map_or(POINT { x: left, y: top }, |d| d.client_point(left, top));
        if matches!(light, DragLight::Held) && self.glass_grab.is_some() {
            let mut preview = Preview::new(vivarium::rgba_to_bgra_premul(&fb.rgba), fb.w, fb.h);
            preview.present(self.hwnd, self.desktop.as_ref(), rect);
            self.glass_preview = Some(preview);
            return;
        }
        if layers.bitmap.as_ref().is_none_or(|b| !b.fits(fb.w, fb.h)) {
            layers.bitmap = LayeredBitmap::new(fb.w, fb.h);
            regions = vec![Rect::full(fb)];
        }
        let Some(bitmap) = layers.bitmap.as_mut() else { return };
        let pixels = bitmap.pixels();
        for clip in &regions {
            for row in clip.rows(fb.w) {
                vivarium::write_bgra_premul(&mut pixels[row.clone()], &fb.rgba[row]);
            }
        }
        let dirty = regions.iter().copied().reduce(Rect::union)
            .filter(|r| *r != Rect::full(fb))
            .map(|r| RECT {
                left: r.left as i32, top: r.top as i32,
                right: r.right as i32, bottom: r.bottom as i32,
            });
        let target = self.desktop.as_ref().map_or(self.hwnd, |d| d.visual);
        let uploaded = unsafe { bitmap.present(target, dst, alpha, dirty) };
        #[cfg(test)]
        if uploaded {
            self.uploads += 1;
        }
        if uploaded && reusable {
            layers.presented = Some(Presented { origin, light, poses });
        }
    }
}

pub(super) fn cancel(app: &mut AppState, hwnd: HWND) -> bool {
    let Some(c) = &mut app.cage else { return false };
    if !c.transfer.is_some_and(|t| c.owner(t) == hwnd) {
        return false;
    }
    c.restore(&mut app.chars);
    true
}

pub(super) fn drag(app: &mut AppState, owner: HWND, pt: POINT, release: bool) -> bool {
    let Some(c) = &mut app.cage else { return false };
    let Some(mut t) = c.transfer.filter(|t| c.owner(*t) == owner) else {
        return false;
    };
    let Some(ch) = app.chars.iter_mut().find(|ch| ch.hwnd as usize == t.id) else {
        c.transfer = None;
        return false;
    };
    if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 {
        c.restore(&mut app.chars);
        return true;
    }
    // User32 may send WM_MOUSEMOVE at the capture point when the cursor changes.
    if !t.moved && (release || c.transfer_start == (pt.x, pt.y)) {
        if release {
            c.restore(&mut app.chars);
        }
        return true;
    }
    let r = c.rect();
    let (w, h) = c.wallpaper.fit.map_or(
        ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32), |f| f.size,
    );
    let sx = w as f64 / c.cfg.logical_w as f64;
    let sy = h as f64 / c.cfg.logical_h as f64;
    let local = c.wallpaper.local((pt.x - r.left, pt.y - r.top));
    let logical = (local.0 as f64 / sx, local.1 as f64 / sy);
    let visible = c.cfg.enabled && !c.editing()
        && unsafe {
            PtInRect(&r, pt) != 0 && {
                let style = GetWindowLongW(c.hwnd, GWL_EXSTYLE);
                let transparent = WS_EX_TRANSPARENT as i32;
                if style & transparent != 0 {
                    SetWindowLongW(c.hwnd, GWL_EXSTYLE, style & !transparent);
                }
                PICK_THROUGH.with(|w| w.set(ch.hwnd));
                let hit = WindowFromPoint(pt);
                PICK_THROUGH.with(|w| w.set(ptr::null_mut()));
                if style & transparent != 0 {
                    SetWindowLongW(c.hwnd, GWL_EXSTYLE, style);
                }
                hit == c.hwnd && c.desktop.as_ref().is_none_or(|d| d.empty_at(pt))
            }
        };
    let inner = vivarium::inner_rect(c.cfg.logical_w, c.cfg.logical_h);
    let layout = c.layout.cage(inner);
    let sr = sprite_for_state(&State::Grabbed, ch.facing, &ch.assets.animations);
    let (nw, _) = ch.assets.cage.native_size(&sr.name);
    let off = (0.5 - t.anchor.0)
        * vivarium::mate_logical_width(
            nw,
            habitat::body_size(ch.species),
            ch.assets.canonical_width,
        );
    c.residents.move_to(local, inner, sx, sy);
    let preferred = c.residents.held_foot_x(sx).unwrap_or(logical.0 + off);
    let was_inside = !t.moved || t.inside();
    t.update(&c.cfg, &layout, ch.species, logical, visible, preferred);
    c.transfer = Some(t);
    if t.inside() && t.source == Affiliation::Vivarium {
        if ch.visible {
            unsafe {
                ShowWindow(ch.hwnd, SW_HIDE);
            }
            ch.visible = false;
        }
    } else {
        let dpi = windows_wm::dpi_at(pt, ch.hwnd);
        if let Some(sprite) = ch.assets.sprite(&sr.name, sr.mirror, dpi) {
            ch.dpi = dpi;
            ch.char_pos = t.origin_at(
                (pt.x as f64, pt.y as f64),
                (sprite.w as f64, sprite.h as f64),
            );
            let (x, y) = ch.char_pos;
            let alpha = if t.inside() { 0 } else { 255 };
            if !t.inside() {
                if was_inside || release {
                    windows_wm::list_windows_into(&mut app.win_cache.wins);
                }
                app.win_cache.ticks_until_refresh = 0;
            }
            let snap = !t.inside() && desktop_target(ch, pt, &app.win_cache.wins).1.is_some();
            let light = if snap {
                DragLight::Landing
            } else {
                DragLight::Held
            };
            unsafe {
                pointer::draw(ch.hwnd, &sprite, light, x.round() as i32, y.round() as i32, alpha);
                SetWindowPos(
                    ch.hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
            ch.visible = true;
        }
    }
    if release {
        match t.destination {
            Destination::Cage(Some(foot)) => {
                c.transfer = None;
                c.residents.cancel();
                house_pet(ch, foot);
            }
            Destination::Cage(None) => c.restore(&mut app.chars),
            Destination::Desktop => {
                c.transfer = None;
                c.residents.cancel();
                if ch.occupant.take().is_some() {
                    vivarium::startup::remember(ch.startup_key.as_deref(), Affiliation::Desktop);
                }
                ch.aquatic = None;
                ch.anim_state = State::Grabbed;
                release_desktop(ch, pt, &app.win_cache.wins);
                ch.last_tick = Instant::now();
            }
        }
    }
    true
}

pub(super) fn house_pet(ch: &mut CharState, (x, y): (f64, f64)) {
    ch.drag_origin = None;
    ch.pending_drop = false;
    ch.aquatic = None;
    ch.snap_highlight = false;
    ch.drag_moved = false;
    if ch.occupant.is_none() {
        vivarium::startup::remember(ch.startup_key.as_deref(), Affiliation::Vivarium);
    }
    ch.occupant = Some(Occupant {
        x,
        y,
        behavior: Default::default(),
    });
    ch.visible = false;
    ch.drag_offset = None;
    ch.bubble_state = None;
    unsafe {
        ShowWindow(ch.hwnd, SW_HIDE);
        if !ch.bubble_hwnd.is_null() {
            ShowWindow(ch.bubble_hwnd, SW_HIDE);
        }
    }
}

pub(super) fn sync(app: &mut AppState) {
    let residents = app.chars.iter().filter_map(|ch| {
        ch.occupant.as_ref().map(|o| {
            (
                ch.species,
                ch.pet_name.as_deref().unwrap_or(ch.species),
                o.x,
            )
        })
    });
    let parts = app.cage.as_ref().map(|c| &c.layout.parts);
    if let Some((active, changed)) = app.sync.tick(
        &app.lang,
        parts,
        app.cage
            .as_ref()
            .is_some_and(|c| c.editing() || c.resize.is_some() || c.transfer.is_some()),
        residents,
    ) {
        if let Some(id) = active {
            if let Err(e) = switch(app, id) {
                app.sync.error(&e)
            }
        }
        if changed {
            app.library.reply(Ok(()));
        }
    }
}

pub(super) fn switch(app: &mut AppState, id: u64) -> std::io::Result<()> {
    let c = app
        .cage
        .as_mut()
        .ok_or_else(|| std::io::Error::other("Cage window unavailable"))?;
    if c.editing() {
        return Err(std::io::Error::other(if app.lang == "ja" {
            "編集中の配置を確定またはキャンセルしてから切り替えてください。"
        } else {
            "Apply or cancel the editor changes before switching."
        }));
    }
    let residents = app.chars.iter().enumerate().filter_map(|(i, ch)| {
        ch.occupant.as_ref().map(|o| {
            (
                i,
                ch.species,
                ch.pet_name.as_deref().unwrap_or(ch.species),
                o.x,
            )
        })
    });
    let next = vivarium::library::Switch::prepare(id, &c.cfg, &app.lang, residents)?;
    c.restore(&mut app.chars);
    c.residents.cancel();
    c.cfg = next.config;
    c.cycle = Default::default();
    c.layout = next.layout;
    c.layers = None;
    c.last_draw = None;
    for (i, (x, y)) in next.feet {
        app.chars[i].occupant = Some(Occupant {
            x,
            y,
            behavior: Default::default(),
        });
    }
    Ok(())
}

pub(super) fn place_startup(app: &mut AppState) {
    let Some(c) = app.cage.as_mut().filter(|c| c.cfg.enabled) else {
        for ch in &app.chars {
            vivarium::startup::fallback(ch.startup_key.as_deref());
        }
        return;
    };
    let history = vivarium::startup::History::load();
    let inner = vivarium::inner_rect(c.cfg.logical_w, c.cfg.logical_h);
    let layout = c.layout.cage(inner);
    for ch in &mut app.chars {
        if let Some(foot) = history.startup_foot(
            ch.startup_key.as_deref(), ch.species, &c.cfg, &layout, c.layout.current.bank.as_ref(),
        ) {
            house_pet(ch, foot);
        }
    }
}

pub(super) fn enter(app: &mut AppState, id: Option<usize>) {
    if app.cage.is_none() { app.cage = Cage::open(); }
    let Some(c) = &mut app.cage else { return };
    c.restore(&mut app.chars);
    let mut entered = false;
    for ch in &mut app.chars {
        if ch.occupant.is_none() && id.is_none_or(|id| ch.menu_id == id) {
            if let Some(point) = c.foot(ch.species) {
                house_pet(ch, point);
                entered = true;
            }
        }
    }
    if entered {
        if !c.visible() { c.toggle(&mut app.chars); }
        c.last_draw = None;
        c.tick(&mut app.chars, app.lang == "ja");
    }
}

pub(super) fn leave(app: &mut AppState, id: Option<usize>) {
    let Some(c) = app.cage.as_mut() else { return };
    c.restore(&mut app.chars);
    // Read the cage bounds in the caller's Free Roam coordinate space.
    let r = c.rect();
    for ch in app.chars.iter_mut().filter(|ch| id.is_none_or(|id| ch.menu_id == id)) {
        if let Some(o) = ch.occupant.take() {
            vivarium::startup::remember(ch.startup_key.as_deref(), Affiliation::Desktop);
            let (fx, fy) = c.wallpaper.project(&c.cfg, o.x, o.y);
            let x = r.left as f64 + fx * (r.right - r.left) as f64;
            let y = r.top as f64 + fy * (r.bottom - r.top) as f64;
            let point = POINT { x: x.round() as i32, y: y.round() as i32 };
            let (w, h) = ch.assets.size("s-stand", windows_wm::dpi_at(point, ch.hwnd));
            ch.last_sprite_w = w;
            ch.char_pos = (x - w / 2., y - h);
            ch.anim_state = State::Falling {
                vx: 0.,
                vy: 0.,
                shocked: 0.,
            };
            ch.aquatic = None;
            ch.surface = Surface::Airborne;
            ch.last_tick = Instant::now();
        }
    }
}
impl Drop for Cage {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_grab_survives_mixed_dpi_round_trips() {
        let start = RECT {
            left: 50,
            top: 120,
            right: 850,
            bottom: 420,
        };
        let pt = POINT { x: 723, y: 201 };
        let grab = GlassGrab::new(pt, start);
        for (x, y, dpi) in [(-1400, 350, 144), (920, -1250, 192), (723, 201, 96)] {
            let r = grab.frame(POINT { x, y }, 800 * dpi / 96, 300 * dpi / 96);
            assert!(((x - r.left) as f64 - 673. * dpi as f64 / 96.).abs() <= 0.5);
            assert!(((y - r.top) as f64 - 81. * dpi as f64 / 96.).abs() <= 0.5);
        }
    }

    #[test]
    fn hidden_layered_window_skips_still_frames_and_refreshes_live_water() {
        let mut cage = Cage::create(
            VivariumConfig {
                enabled: false,
                logical_w: habitat::logical_width(120),
                logical_h: habitat::logical_width(45),
                display_scale: 0.5,
                habitat: habitat::Habitat::Dry,
                z_order: ZOrder::Normal,
                ..Default::default()
            },
            LayoutLoader::preset(habitat::Habitat::Dry),
            LookConfig::default(),
        ).unwrap();
        cage.tick(&mut [], false);
        assert_eq!(cage.uploads, 0);
        assert!(cage.last_draw.is_none());
        // Keep the native window hidden for the entire test.
        cage.cfg.enabled = true;
        let step = |c: &mut Cage| {
            c.last_draw = Some(Instant::now() - std::time::Duration::from_millis(100));
            c.tick(&mut [], false);
        };
        cage.tick(&mut [], false);
        assert_eq!(cage.uploads, 1);
        for _ in 0..12 {
            step(&mut cage);
        }
        assert_eq!(cage.uploads, 1);
        cage.last_draw = None;
        cage.tick(&mut [], false);
        assert_eq!(cage.uploads, 2);
        cage.cfg.backing_scale = 0.;
        step(&mut cage);
        assert_eq!(cage.uploads, 3);
        // A cancelled preview must not alter geometry or discard cached layers.
        let rect = cage.rect();
        use vivarium::{EDGE_BOTTOM as B, EDGE_LEFT as L, EDGE_RIGHT as R, EDGE_TOP as T};
        let size = (cage.cfg.logical_w, cage.cfg.logical_h);
        for edge in [L, R, T, B, L | T, L | B, R | T, R | B] {
            let axis = |lo, hi, low, high| {
                if edge & low != 0 {
                    (lo + 1, -1)
                } else if edge & high != 0 {
                    (hi - 2, 1)
                } else {
                    ((lo + hi) / 2, 0)
                }
            };
            let (x, dx) = axis(rect.left, rect.right, L, R);
            let (y, dy) = axis(rect.top, rect.bottom, T, B);
            let point = |distance| POINT { x: x + distance * dx, y: y + distance * dy };
            assert_eq!(cage.start_resize(point(0)), Some(edge));
            cage.preview_resize(point(0));
            assert!(!cage.resize.unwrap().moved);
            cage.preview_resize(point(1));
            assert!(cage.resize.unwrap().moved);
            assert_eq!(cage.resize.unwrap().size, size);
            cage.preview_resize(point(80));
            assert_ne!(cage.resize.unwrap().size, size);
            assert_eq!((cage.cfg.logical_w, cage.cfg.logical_h), size);
            cage.preview_resize(point(0));
            assert_eq!(cage.resize.unwrap().size, size);
            assert!(cage.resize.unwrap().moved);
            cage.preview_resize(point(80));
            cage.finish_resize(&mut [], false);
            assert!(cage.resize.is_none() && cage.layers.is_some());
            assert_eq!((cage.rect().left, cage.rect().top), (rect.left, rect.top));
        }
        cage.cfg.habitat = habitat::Habitat::Pond;
        cage.layout = LayoutLoader::preset(cage.cfg.habitat);
        cage.layers = None;
        step(&mut cage);
        step(&mut cage);
        assert_eq!(cage.uploads, 5);

        cage.cfg.habitat = habitat::Habitat::Branches;
        cage.layout = LayoutLoader::preset(cage.cfg.habitat);
        cage.layers = None;
        let before = cage.uploads;
        step(&mut cage);
        step(&mut cage);
        assert_eq!(cage.uploads, before + 1);
        assert!(cage.foot("bearded_dragon").is_some());
    }
}
