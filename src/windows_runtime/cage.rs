//! The Win32 cage owns a layered window. Resident physics stays in cage-logical pixels.
use super::*;
use crate::vivarium::{self, Framebuffer, LayoutLoader, LookConfig, VivariumConfig, habitat};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
    GetDpiForWindow, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
};

pub(super) const ENTER: usize = 8;
pub(super) const LEAVE: usize = 9;
const CLASS: &str = "PetitMatesVivarium";

struct CageDpiContext(DPI_AWARENESS_CONTEXT);

impl CageDpiContext {
    fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for CageDpiContext {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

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
            WM_NCHITTEST if GetAsyncKeyState(VK_CONTROL as i32) < 0 => HTCAPTION as isize,
            WM_NCHITTEST => HTTRANSPARENT as isize,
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
            hwnd,
            cfg,
            layout,
            look: vivarium::LookLoader::load().current,
            layers: None,
            last_draw: None,
        })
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
        let _dpi_context = CageDpiContext::enter();
        // A stationary layered window can retain its old HWND DPI until its
        // bounds change. Sample the display containing the cage as well.
        let dpi = unsafe {
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            let interactive = GetAsyncKeyState(VK_CONTROL as i32) < 0;
            if interactive == (style & WS_EX_TRANSPARENT != 0) {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style ^ WS_EX_TRANSPARENT) as i32);
            }
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let (mut x, mut y) = (0, 0);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 && x > 0 {
                x
            } else {
                GetDpiForWindow(self.hwnd).max(96)
            }
        } as f64
            / 96.;
        if self.cfg.backing_scale != dpi {
            self.cfg.backing_scale = dpi;
            self.layers = None;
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
            poses.push((x, y, w, h, pixels, occ.behavior.behind_shelter()));
        }
        let mates = poses
            .iter()
            .map(|(x, y, w, h, pixels, behind)| vivarium::MateBlit {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                src_w: *w,
                src_h: *h,
                rgba: pixels,
                behind_shelter: *behind,
            })
            .collect::<Vec<_>>();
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
    let _dpi_context = CageDpiContext::enter();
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
