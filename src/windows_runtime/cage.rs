//! The Win32 cage owns a layered window. Resident physics stays in cage-logical pixels.
use super::*;
use crate::vivarium::drag::{ResidentDrag, ResidentPose};
use crate::vivarium::{self, Framebuffer, LayoutLoader, LookConfig, VivariumConfig, habitat};
pub(super) const ENTER: usize = 8;
pub(super) const LEAVE: usize = 9;
const CLASS: &str = "PetitMatesVivarium";

pub(super) struct Occupant {
    x: f64,
    y: f64,
    behavior: habitat::Resident,
}

struct Layers {
    back: Framebuffer,
    glass: Framebuffer,
    shelter: Option<Framebuffer>,
    front: Framebuffer,
}

pub(super) struct Cage {
    residents: ResidentDrag,
    hwnd: HWND,
    cfg: VivariumConfig,
    layout: LayoutLoader,
    look: LookConfig,
    layers: Option<Layers>,
    last_draw: Option<Instant>,
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST if GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let mut pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut pt);
                let resident = APP.with(|cell| {
                    let Ok(state) = cell.try_borrow() else { return true };
                    state.as_ref().and_then(|app| app.cage.as_ref()).is_some_and(|c| c.pick((pt.x, pt.y)).is_some())
                });
                if resident { HTCLIENT as isize } else { HTCAPTION as isize }
            }
            WM_LBUTTONDOWN if GetAsyncKeyState(VK_CONTROL as i32) < 0 => {
                let pt = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                let started = APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return false };
                    let Some(c) = state.as_mut().and_then(|app| app.cage.as_mut()) else { return false };
                    c.pick(pt).is_some_and(|id| c.residents.begin(id, pt))
                });
                if started { SetCapture(hwnd); }
                else { return DefWindowProcW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, GetMessagePos() as isize); }
                0
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if GetCapture() == hwnd && GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 => {
                let pt = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                APP.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    let Some(app) = state.as_mut() else { return };
                    let Some(c) = &mut app.cage else { return };
                    let (w, h) = (c.cfg.logical_w, c.cfg.logical_h);
                    let (pw, ph) = c.cfg.pixel_size();
                    let sx = pw as f64 / w as f64;
                    let inner = vivarium::inner_rect(w, h);
                    c.residents.move_to(pt, inner, sx, ph as f64 / h as f64);
                    if msg != WM_LBUTTONUP { return; }
                    let Some((id, preferred)) = c.residents.finish(sx) else { return };
                    let Some(ch) = app.chars.iter_mut().find(|ch| ch.hwnd as usize == id) else { return };
                    let Some(occ) = &mut ch.occupant else { return };
                    if let Some(foot) = habitat::foothold(&c.layout.cage(inner), ch.species, preferred) {
                        (occ.x, occ.y) = foot;
                        occ.behavior = Default::default();
                    }
                });
                if msg == WM_LBUTTONUP { ReleaseCapture(); }
                0
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                APP.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(c) = state.as_mut().and_then(|app| app.cage.as_mut()) {
                            c.residents.cancel();
                        }
                    }
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (msg == WM_ENTERSIZEMOVE) as isize);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_DPICHANGED => {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Cage {
    fn open() -> Option<Self> {
        let mut cfg = crate::user_config::load().vivarium;
        cfg.habitat = habitat::Habitat::Pond;
        cfg.logical_w = habitat::logical_width(120);
        cfg.clamp();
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
        let layout = LayoutLoader::load(cfg.habitat);
        if let Some(name) = &layout.current.background {
            cfg.back.image.clone_from(name);
            cfg.back.kind = if name.is_empty() {
                vivarium::BackKind::Gradient
            } else {
                vivarium::BackKind::Image
            };
            cfg.back.opacity = if name.is_empty() { 0. } else { 1. };
        }
        Some(Self {
            residents: ResidentDrag::default(),
            hwnd,
            cfg,
            layout,
            look: vivarium::LookLoader::load().current,
            layers: None,
            last_draw: None,
        })
    }

    fn pick(&self, pt: (i32, i32)) -> Option<usize> {
        let layers = self.layers.as_ref()?;
        self.residents.pick(pt, Some(&layers.front), layers.shelter.as_ref())
    }

    fn rect(&self) -> RECT {
        unsafe {
            let mut r = mem::zeroed();
            GetWindowRect(self.hwnd, &mut r);
            r
        }
    }

    pub(super) fn tick(&mut self, chars: &mut [CharState]) {
        let now = Instant::now();
        let dt = self
            .last_draw
            .map_or(0., |last| now.duration_since(last).as_secs_f64());
        if self.last_draw.is_some() && dt < 1. / 12. {
            return;
        }
        self.last_draw = Some(now);
        unsafe {
            if self.residents.captured().is_some() && GetCapture() != self.hwnd {
                self.residents.cancel();
            }
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            let interactive = GetAsyncKeyState(VK_CONTROL as i32) < 0 || self.residents.captured().is_some() || GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) != 0;
            if interactive == (style & WS_EX_TRANSPARENT != 0) {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style ^ WS_EX_TRANSPARENT) as i32);
            }
        }
        let dpi = windows_wm::window_dpi(self.hwnd) as f64 / 96.;
        if self.cfg.backing_scale != dpi {
            self.cfg.backing_scale = dpi;
            self.layers = None;
            self.residents.cancel();
            let (width, height) = self.cfg.pixel_size();
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    ptr::null_mut(),
                    0,
                    0,
                    width as i32,
                    height as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        let cfg = &self.cfg;
        let inner = vivarium::inner_rect(cfg.logical_w, cfg.logical_h);
        let cage = self.layout.cage(inner);
        let layers = self.layers.get_or_insert_with(|| {
            let (mut back, glass) = vivarium::static_layers(cfg, &self.look);
            let (props, shelter, front) =
                vivarium::bake_prop_layers(cfg, &cage, &self.layout.parts);
            vivarium::over_layer(&mut back, &props);
            // Windows hit-tests layered windows by alpha. Keep clear glass
            // pickable under Ctrl; WS_EX_TRANSPARENT handles ordinary clicks.
            for pixel in back.rgba.chunks_exact_mut(4) {
                pixel[3] = pixel[3].max(1);
            }
            Layers {
                back,
                glass,
                shelter,
                front,
            }
        });
        let sx = layers.back.w as f64 / cfg.logical_w as f64;
        let sy = layers.back.h as f64 / cfg.logical_h as f64;
        let daylight = (7..18).contains(&chrono::Timelike::hour(&chrono::Local::now()));
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let mut poses = Vec::new();
        let mut rng = rand::rng();
        for ch in chars {
            let Some(occ) = &mut ch.occupant else {
                continue;
            };
            if self.residents.captured() != Some(ch.hwnd as usize) {
                occ.behavior.tick(
                    ch.species,
                    &cage,
                    &mut occ.x,
                    &mut occ.y,
                    &mut ch.facing,
                    dt.min(0.3),
                    daylight,
                    &mut rng,
                );
            }
            let sr = occ.behavior.sprite(ch.facing);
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
            let x = (occ.x * sx - fx).round() as i32;
            let y = (foot * sy - fy).round() as i32;
            poses.push(ResidentPose { id: ch.hwnd as usize, x, y, w, h, rgba: pixels,
                behind: occ.behavior.behind_shelter(), foot_x: occ.x });
        }
        let moving_cage = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) != 0 };
        let mut point = POINT { x: 0, y: 0 };
        let over = unsafe {
            !moving_cage && GetAsyncKeyState(VK_CONTROL as i32) < 0 && GetCapture().is_null()
                && GetCursorPos(&mut point) != 0 && WindowFromPoint(point) == self.hwnd
        };
        let pointer = over.then(|| {
            unsafe { ScreenToClient(self.hwnd, &mut point); }
            (point.x, point.y)
        });
        let poses = self.residents.frame(poses, pointer, Some(&layers.front), layers.shelter.as_ref());
        let light = if moving_cage {
            DragLight::Held
        } else if over && self.residents.hover.is_none() && self.residents.captured().is_none() {
            DragLight::Hover
        } else {
            DragLight::Off
        };
        let mates = poses.iter().map(ResidentPose::blit).collect::<Vec<_>>();
        let fb = vivarium::composite_layers(
            cfg,
            &self.look,
            &layers.back,
            &layers.glass,
            layers.shelter.as_ref(),
            &layers.front,
            &cage,
            &mates,
            time,
            light,
        );
        let bgra = vivarium::rgba_to_bgra_premul(&fb.rgba);
        let rect = self.rect();
        unsafe {
            set_layered_content(
                self.hwnd,
                &bgra,
                fb.w as i32,
                fb.h as i32,
                rect.left,
                rect.top,
                255,
            );
        }
    }
}

pub(super) fn enter(app: &mut AppState) {
    if app.cage.is_none() {
        app.cage = Cage::open();
    }
    let Some(c) = &mut app.cage else { return };
    let inner = vivarium::inner_rect(c.cfg.logical_w, c.cfg.logical_h);
    let layout = c.layout.cage(inner);
    for ch in &mut app.chars {
        if ch.occupant.is_some() {
            continue;
        }
        let x = match ch.species {
            "pond_turtle" => 0.30,
            "bearded_dragon" => 0.82,
            _ => continue,
        };
        let fraction = c
            .layout
            .current
            .bank
            .as_ref()
            .map_or(x, |b| b.from_pool_side(x));
        let preferred = inner.x as f64 + inner.w as f64 * fraction;
        let Some((x, y)) = habitat::foothold(&layout, ch.species, preferred) else {
            continue;
        };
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
    c.last_draw = None;
    c.tick(&mut app.chars);
    unsafe {
        SetWindowPos(
            c.hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub(super) fn leave(app: &mut AppState) {
    let Some(c) = app.cage.take() else { return };
    // Read the cage bounds in the caller's Free Roam coordinate space.
    let r = c.rect();
    for ch in &mut app.chars {
        if let Some(o) = ch.occupant.take() {
            let sx = (r.right - r.left) as f64 / c.cfg.logical_w as f64;
            let sy = (r.bottom - r.top) as f64 / c.cfg.logical_h as f64;
            ch.char_pos = (r.left as f64 + o.x * sx, r.top as f64 + o.y * sy);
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
