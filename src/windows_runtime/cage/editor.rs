//! The web view owns controls only. The cage thread owns the draft and hit testing.
use super::*;
use crate::vivarium::{backdrops::ALL, edit::PX_PER_CM, editor::*, library::LibraryWindow};
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
struct Input {
    tag: isize,
    #[serde(default)]
    value: f64,
}
pub(super) struct Editor {
    pub(super) state: Session,
    window: LibraryWindow,
    ready: bool,
    pub(super) dirty: bool,
    base: Option<(vivarium::BackConfig, Framebuffer, Framebuffer)>,
}
impl Editor {
    pub(super) fn layers(&mut self, cfg: &VivariumConfig, look: &LookConfig) -> (Framebuffer, Framebuffer) {
        if self
            .base
            .as_ref()
            .is_none_or(|(name, b, _)| name != &cfg.back || (b.w, b.h) != cfg.pixel_size())
        {
            let (back, glass) = vivarium::static_layers(cfg, look);
            self.base = Some((cfg.back.clone(), back, glass));
        }
        let (_, back, glass) = self.base.as_ref().unwrap();
        (back.clone(), glass.clone())
    }

    fn update(&mut self, parts: &vivarium::PartCatalog, error: Option<&str>) {
        if !self.ready {
            return;
        }
        let s = &self.state;
        let ja = s.ja;
        let label = |a, b| jp(ja, a, b);
        let mut categories = vec![label("すべて", "All")];
        categories.extend(GROUPS.iter().map(|g| label(g.ja, g.en)));
        let mut view = json!({
            "tab": s.tab, "category": s.category, "categories": categories, "error": error,
            "armed": s.armed.is_some(), "page": 0, "pages": 1,
        });
        if s.tab == 0 {
            let ids: Vec<_> = picker_ids(s.category, parts).collect();
            view["page"] = json!(s.page);
            view["pages"] = json!(ids.len().div_ceil(LIB_PAGE).max(1));
            view["cards"] = json!(
                ids.into_iter()
                    .skip(s.page * LIB_PAGE)
                    .take(LIB_PAGE)
                    .enumerate()
                    .map(|(n, id)| {
                        let p = &parts[id];
                        json!({
                            "id": id, "tag": MATERIAL + n as isize, "name": prop_name(id, p, ja),
                            "width": format!("{:.1} cm", p.dest_w as f64 / PX_PER_CM),
                            "active": s.armed.as_deref() == Some(id),
                        })
                    })
                    .collect::<Vec<_>>()
            );
            if let Some(i) = s.selected {
                let item = &s.draft.instances[i];
                view["selection"] = json!({
                    "index": i, "size": s.dimensions(parts), "scale": (item.scale * 100.).round(),
                    "angle": item.angle_deg, "flip": item.flip_x,
                });
            }
        } else if s.tab == 1 {
            if let Some(values) = s.terrain_values(parts) {
                view["terrain"] = json!({
                    "values": values, "right": s.draft.bank.as_ref().unwrap().pool_on_right,
                    "maxStart": s.preview.inner.w as f64 / PX_PER_CM * 0.8,
                });
            }
        } else {
            view["page"] = json!(s.bg_page);
            view["pages"] = json!(ALL.len().div_ceil(BG_PAGE_SIZE));
            let page = ALL
                .iter()
                .enumerate()
                .skip(s.bg_page * BG_PAGE_SIZE)
                .take(BG_PAGE_SIZE);
            view["cards"] = Value::Array(page.map(|(i, b)| json!({
                "id": b.id, "tag": BG + i as isize, "name": label(b.ja, b.en), "active": s.active_bg() == b.id,
            })).collect());
        }
        if let Err(e) = self.window.send(&view) {
            eprintln!("Cannot update Vivarium editor: {e}");
        }
    }
}

impl Cage {
    pub(in crate::windows_runtime) fn editing(&self) -> bool {
        self.editor.is_some()
    }

    pub(in crate::windows_runtime) fn edit(
        &mut self,
        chars: &mut [CharState],
        lang: &str,
    ) -> std::io::Result<()> {
        if !self.visible() {
            return Ok(());
        }
        if let Some(e) = &mut self.editor {
            return e.window.send(&json!({"focus":true}));
        }
        self.restore(chars);
        self.residents.cancel();
        // At startup the cage may still have its placeholder window size.
        self.refresh_geometry();
        let r = self.rect();
        let work = windows_wm::screen_for_rect(&r).unwrap_or_else(windows_wm::screen_info);
        let scale = windows_wm::window_dpi(self.hwnd) as f64 / 96.;
        let (width, height) = (496. * scale, 606. * scale);
        let gap = 12. * scale;
        let right = r.right as f64 + gap;
        let x = if right + width <= work.left + work.width {
            right
        } else {
            r.left as f64 - width - gap
        };
        let y = (r.top as f64 + r.bottom as f64 - height) / 2.;
        let mut window = LibraryWindow::default();
        window.open_editor(
            lang,
            x.clamp(work.left, (work.left + work.width - width).max(work.left)) as i32,
            y.clamp(work.top, (work.top + work.height - height).max(work.top)) as i32,
        )?;
        let state = Session::new(&mut self.layout, &self.cfg, lang == "ja");
        self.editor = Some(Editor {
            state,
            window,
            ready: false,
            dirty: true,
            base: None,
        });
        // The desktop visual lives under Explorer. Temporarily use the input popup
        // itself for drawing and put it back at its configured level on exit.
        unsafe {
            if self.desktop.take().is_some() {
                let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED as i32));
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, style);
            }
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.last_draw = None;
        Ok(())
    }

    fn end_edit(&mut self) {
        if self.editor.take().is_none() {
            return;
        }
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            let flags = SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE;
            if self.cfg.z_order != ZOrder::Front {
                SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                if self.cfg.z_order == ZOrder::Desktop {
                    SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, flags);
                    self.next_shell_check = Instant::now();
                }
            }
        }
        self.layers = None;
        self.last_draw = None;
    }

    pub(super) fn editor_input(&mut self, msg: u32, lp: LPARAM) -> bool {
        let r = self.rect();
        let Some(e) = &mut self.editor else { return false };
        let x = lp as i16 as f64 * self.cfg.logical_w as f64 / (r.right - r.left).max(1) as f64;
        let y = (lp >> 16) as i16 as f64 * self.cfg.logical_h as f64 / (r.bottom - r.top).max(1) as f64;
        match msg {
            WM_LBUTTONDOWN => {
                let grab = e.state.down((x, y), &self.layout.parts);
                e.dirty = true;
                e.update(&self.layout.parts, None);
                return grab;
            }
            WM_MOUSEMOVE => e.dirty |= e.state.dragged((x, y), &self.layout.parts),
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
                e.state.up();
            }
            _ => {}
        }
        false
    }

    pub(in crate::windows_runtime) fn poll_editor(&mut self, chars: &mut [CharState]) -> bool {
        let Some(e) = &mut self.editor else { return false };
        let mut changed = false;
        let mut error = None;
        // Coalesce continuous slider input before drawing or sending another snapshot.
        for _ in 0..64 {
            let Some(line) = e.window.request_line() else {
                break;
            };
            let Ok(Input { tag, value }) = serde_json::from_str::<Input>(&line) else {
                continue;
            };
            match tag {
                0 => e.ready = true,
                CANCEL => {
                    self.end_edit();
                    return false;
                }
                APPLY => {
                    let residents = chars
                        .iter()
                        .enumerate()
                        .filter_map(|(i, ch)| ch.occupant.as_ref().map(|o| (i, ch.species, o.x)));
                    let modified = e.state.modified();
                    match e.state.apply(&mut self.layout, self.cfg.habitat, residents) {
                        Ok(feet) => {
                            for (i, (x, y)) in feet {
                                chars[i].occupant = Some(Occupant {
                                    x,
                                    y,
                                    behavior: Default::default(),
                                });
                            }
                            self.end_edit();
                            return modified;
                        }
                        Err(msg) => {
                            error = Some(msg);
                            break;
                        }
                    }
                }
                _ => {
                    error = e
                        .state
                        .change(tag, value, &self.layout.parts)
                        .err()
                        .map(String::from);
                    e.dirty |= matches!(tag, TERRAIN..=POOL_SIDE | SCALE..=FLIP | BG..);
                }
            }
            changed = true;
        }
        if !e.window.running() {
            self.end_edit();
            return false;
        }
        if changed || error.is_some() {
            e.update(&self.layout.parts, error.as_deref());
        }
        false
    }
}
