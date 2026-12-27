//! Win32 capture and placement for the shared inspector.
use super::*;
pub(super) use crate::vivarium::editor::Editor;
use crate::vivarium::editor::{HEIGHT, Outcome, WIDTH};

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
            return e.focus();
        }
        self.restore(chars);
        self.suspend_wallpaper();
        self.residents.cancel();
        // At startup the cage may still have its placeholder window size.
        self.refresh_geometry();
        let r = self.rect();
        let work = windows_wm::screen_for_rect(&r).unwrap_or_else(windows_wm::screen_info);
        let scale = windows_wm::window_dpi(self.hwnd) as f64 / 96.;
        let (width, height) = ((WIDTH + 16.) * scale, (HEIGHT + 41.) * scale);
        let gap = 12. * scale;
        let right = r.right as f64 + gap;
        let x = if right + width <= work.left + work.width {
            right
        } else {
            r.left as f64 - width - gap
        };
        let y = (r.top as f64 + r.bottom as f64 - height) / 2.;
        self.editor = Some(Editor::open(
            lang,
            x.clamp(work.left, (work.left + work.width - width).max(work.left)) as i32,
            y.clamp(work.top, (work.top + work.height - height).max(work.top)) as i32,
            &mut self.layout,
            &self.cfg,
        )?);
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
        let Some(e) = &mut self.editor else {
            return false;
        };
        let x = lp as i16 as f64 * self.cfg.logical_w as f64 / (r.right - r.left).max(1) as f64;
        let y =
            (lp >> 16) as i16 as f64 * self.cfg.logical_h as f64 / (r.bottom - r.top).max(1) as f64;
        match msg {
            WM_LBUTTONDOWN => {
                let grab = e.session.down((x, y), &self.layout.parts);
                e.dirty = true;
                e.update(&self.layout.parts, None);
                return grab;
            }
            WM_MOUSEMOVE => e.dirty |= e.session.dragged((x, y), &self.layout.parts),
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
                if e.session.up() {
                    e.update(&self.layout.parts, None);
                }
            }
            _ => {}
        }
        false
    }

    pub(in crate::windows_runtime) fn poll_editor(&mut self, chars: &mut [CharState]) -> bool {
        let Some(e) = &mut self.editor else {
            return false;
        };
        let residents = chars
            .iter()
            .enumerate()
            .filter_map(|(i, ch)| ch.occupant.as_ref().map(|o| (i, ch.species, o.x)));
        match e.poll(&mut self.layout, self.cfg.habitat, residents) {
            Outcome::Continue => false,
            Outcome::Close => {
                self.end_edit();
                false
            }
            Outcome::Applied(feet, modified) => {
                for (i, (x, y)) in feet {
                    chars[i].occupant = Some(Occupant {
                        x,
                        y,
                        behavior: Default::default(),
                    });
                }
                self.end_edit();
                modified
            }
        }
    }
}
