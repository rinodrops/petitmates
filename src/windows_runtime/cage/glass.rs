use super::*;

/// A fraction of the undecorated glass, independent of the current display.
#[derive(Clone, Copy)]
pub(super) struct GlassGrab(f64, f64);

impl GlassGrab {
    pub(super) fn new(pt: POINT, r: RECT) -> Self {
        Self(
            (pt.x - r.left) as f64 / (r.right - r.left).max(1) as f64,
            (pt.y - r.top) as f64 / (r.bottom - r.top).max(1) as f64,
        )
    }

    pub(super) fn frame(self, pt: POINT, w: i32, h: i32) -> RECT {
        let left = pt.x - (self.0 * w as f64).round() as i32;
        let top = pt.y - (self.1 * h as f64).round() as i32;
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }

    pub(super) fn frame_at(
        self,
        pt: POINT,
        size: (f64, f64),
        dpi_at: impl FnOnce(POINT) -> u32,
    ) -> RECT {
        let scale = f64::from(dpi_at(pt)) / 96.;
        self.frame(
            pt,
            (size.0 * scale).round() as i32,
            (size.1 * scale).round() as i32,
        )
    }
}

/// Keep the first held frame for the native move loop. Resample the original
/// only when crossing a scale boundary, never a previously scaled preview.
pub(super) struct Preview {
    pixels: Vec<u8>,
    size: (i32, i32),
    shown: Option<(i32, i32)>,
}

impl Preview {
    pub(super) fn new(pixels: Vec<u8>, w: u32, h: u32) -> Self {
        Self {
            pixels,
            size: (w as i32, h as i32),
            shown: None,
        }
    }

    fn scaled(&self, w: usize, h: usize) -> Vec<u8> {
        // Nearest-neighbor keeps premultiplied pixels intact and the input
        // thread responsive, even under x64 emulation on Windows on Arm.
        let (sw, sh) = (self.size.0 as usize, self.size.1 as usize);
        let columns: Vec<_> = (0..w).map(|x| (2 * x + 1) * sw / (2 * w)).collect();
        let mut pixels = vec![0; w * h * 4];
        for (y, row) in pixels.chunks_exact_mut(w * 4).enumerate() {
            let start = (2 * y + 1) * sh / (2 * h) * sw * 4;
            let src = &self.pixels[start..start + sw * 4];
            for (dst, &x) in row.chunks_exact_mut(4).zip(&columns) {
                dst.copy_from_slice(&src[x * 4..x * 4 + 4]);
            }
        }
        pixels
    }

    pub(super) fn present(&mut self, hwnd: HWND, desktop: Option<&desktop::Desktop>, r: RECT) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if self.shown == Some((w, h)) || w <= 0 || h <= 0 {
            return;
        }
        let scaled;
        let pixels = if (w, h) == self.size {
            &self.pixels
        } else {
            scaled = self.scaled(w as usize, h as usize);
            &scaled
        };
        let (visual, pos) = match desktop {
            Some(d) => (d.visual, d.client_point(r.left, r.top)),
            None => (
                hwnd,
                POINT {
                    x: r.left,
                    y: r.top,
                },
            ),
        };
        if unsafe { set_layered_content(visual, pixels, w, h, pos.x, pos.y, 255) } {
            self.shown = Some((w, h));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_once_at_an_offset_grip_changes_size_once() {
        for (lower, upper) in [(96, 144), (96, 192), (144, 192)] {
            for fraction in [0.25, 0.4, 0.5, 0.75] {
                let grab = GlassGrab(0.4, fraction);
                let mut width = 800 * lower as i32 / 96;
                let mut changes = 0;
                for y in (-120..=120).rev().chain([-120; 5]) {
                    let pt = POINT { x: 900, y };
                    let r =
                        grab.frame_at(pt, (800., 300.), |p| if p.y < 0 { upper } else { lower });
                    assert_eq!(
                        r.right - r.left,
                        800 * (if y < 0 { upper } else { lower }) as i32 / 96
                    );
                    if r.right - r.left != width {
                        changes += 1;
                        width = r.right - r.left;
                    }
                    assert!(
                        ((pt.y - r.top) as f64 - fraction * (r.bottom - r.top) as f64).abs() <= 0.5
                    );
                }
                assert_eq!(changes, 1);
            }
        }
    }

    #[test]
    fn native_move_accepts_the_pending_pixel_size_without_rescaling() {
        let cage = Cage::create(
            VivariumConfig {
                enabled: false,
                z_order: ZOrder::Normal,
                ..Default::default()
            },
            LayoutLoader::preset(habitat::Habitat::Dry),
            LookConfig::default(),
        )
        .unwrap();
        unsafe {
            SetWindowLongPtrW(cage.hwnd, GWLP_USERDATA, GLASS_MOVED);
            for (dpi, w, h) in [(192, 1600, 600), (144, 1600, 600), (96, 800, 300)] {
                let mut pending = SIZE { cx: w, cy: h };
                let result = SendMessageW(
                    cage.hwnd,
                    WM_GETDPISCALEDSIZE,
                    dpi,
                    (&mut pending as *mut SIZE) as LPARAM,
                );
                assert_eq!(result, 1);
                assert_eq!((pending.cx, pending.cy), (w, h));
            }
            SetWindowLongPtrW(cage.hwnd, GWLP_USERDATA, 0);
        }
    }

    #[test]
    fn preview_reuses_original_premultiplied_pixels() {
        let p = Preview::new(
            vec![1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12],
            2,
            2,
        );
        let doubled = p.scaled(4, 4);
        assert_eq!(&doubled[0..8], &[1, 2, 3, 4, 1, 2, 3, 4]);
        assert_eq!(&doubled[24..32], &[0; 8]);
        assert_eq!(&doubled[56..64], &[9, 10, 11, 12, 9, 10, 11, 12]);
        assert_eq!(p.scaled(2, 2), p.pixels);
    }
}
