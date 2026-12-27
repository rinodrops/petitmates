use super::*;

#[derive(Clone, Copy)]
pub(super) struct Resize {
    pub edge: u8,
    pub moved: bool,
    start: POINT,
    original: RECT,
    pub scale: f64,
    pub size: (u32, u32),
    pub origin: (i32, i32),
}

impl Cage {
    pub(super) fn edge(&self, pt: POINT) -> u8 {
        if self.wallpaper.active() { return 0; }
        let r = self.rect();
        let dpi = self.cfg.backing_scale;
        let p = (pt.x - r.left, pt.y - r.top);
        if self.pick(p).is_some() {
            return 0;
        }
        vivarium::hit_resize_edges(
            p.0 as f64 / dpi,
            p.1 as f64 / dpi,
            (r.right - r.left) as f64 / dpi,
            (r.bottom - r.top) as f64 / dpi,
            false,
        )
    }

    pub(super) fn start_resize(&mut self, start: POINT) -> Option<u8> {
        let edge = self.edge(start);
        if edge == 0 {
            return None;
        }
        let r = self.rect();
        self.resize = Some(Resize {
            edge,
            moved: false,
            start,
            original: r,
            scale: self.cfg.display_scale * self.cfg.backing_scale,
            size: (self.cfg.logical_w, self.cfg.logical_h),
            origin: (r.left, r.top),
        });
        self.last_draw = None;
        Some(edge)
    }

    pub(super) fn preview_resize(&mut self, pt: POINT) {
        let Some(r) = &mut self.resize else { return };
        // The edge brightens on motion, before the next grid boundary.
        if !r.moved {
            if (pt.x, pt.y) == (r.start.x, r.start.y) {
                return;
            }
            r.moved = true;
            self.last_draw = None;
        }
        let min_w = self
            .layout
            .current
            .min_logical_w(&self.layout.parts, self.cfg.logical_w);
        let (w, h, x, y) = vivarium::resize_from_drag(
            r.edge,
            (pt.x - r.start.x) as f64,
            (pt.y - r.start.y) as f64,
            self.cfg.logical_w,
            self.cfg.logical_h,
            r.original.left as f64,
            r.original.top as f64,
            r.scale,
            false,
            self.cfg.grid,
            min_w,
            vivarium::MIN_LOGICAL_H,
        );
        if r.size != (w, h) {
            r.size = (w, h);
            r.origin = (x.round() as i32, y.round() as i32);
            self.last_draw = None;
        }
    }

    pub(super) fn finish_resize(&mut self, chars: &mut [CharState], commit: bool) {
        let Some(r) = self.resize.take() else { return };
        self.last_draw = None;
        let mut origin = (r.original.left, r.original.top);
        if commit && r.moved && r.size != (self.cfg.logical_w, self.cfg.logical_h) {
            let cage = self.layout.cage(vivarium::inner_rect(r.size.0, r.size.1));
            let feet = chars
                .iter()
                .enumerate()
                .filter_map(|(i, ch)| {
                    ch.occupant
                        .as_ref()
                        .map(|o| habitat::foothold(&cage, ch.species, o.x).map(|p| (i, p)))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(feet) = feet {
                match vivarium::library::Library::resize(r.size.0, r.size.1) {
                    Ok(()) => {
                        self.drop_point = None;
                        origin = r.origin;
                        (self.cfg.logical_w, self.cfg.logical_h) = r.size;
                        self.layers = None;
                        for (i, (x, y)) in feet {
                            chars[i].occupant = Some(Occupant {
                                x,
                                y,
                                behavior: Default::default(),
                            });
                        }
                        if origin != (r.original.left, r.original.top) {
                            crate::user_config::write_vivarium_origin(
                                origin.0 as f64,
                                origin.1 as f64,
                            );
                        }
                    }
                    Err(e) => eprintln!("Cannot save cage dimensions: {e}"),
                }
            }
        }
        let (w, h) = self.cfg.pixel_size();
        unsafe {
            SetWindowPos(
                self.hwnd,
                ptr::null_mut(),
                origin.0,
                origin.1,
                w as i32,
                h as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
