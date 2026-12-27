//! Baked scenery outside the playable rectangle never enters the layout.
use super::Fit;
use crate::vivarium::damage::Rect;
use crate::vivarium::{
    CageLayout, Framebuffer, LayoutLoader, LookConfig, Pose, VivariumConfig, compose, cycle::Cycle,
    layout::BankSpec,
};

pub enum Scenery {
    Glass(Framebuffer),
    Wallpaper {
        fit: Fit,
        canvas: Framebuffer,
        exterior: Vec<u8>,
    },
}

impl Scenery {
    pub fn bake(
        cfg: &VivariumConfig,
        fit: Option<Fit>,
        look: &LookConfig,
        cage: &CageLayout,
        layout: &LayoutLoader,
    ) -> (Framebuffer, Self) {
        let Some(fit) = fit else {
            let (back, glass) = compose::static_layers(cfg, look);
            return (back, Self::Glass(glass));
        };
        let (w, h) = fit.screen;
        let mut canvas = Framebuffer {
            w,
            h,
            rgba: vec![0; w as usize * h as usize * 4],
        };
        compose::backdrop(&mut canvas, cfg, [0, 0, w, h]);
        fit.extend(&mut canvas, cage, layout);
        let (w, h) = fit.size;
        let mut back = Framebuffer {
            w,
            h,
            rgba: Vec::with_capacity(w as usize * h as usize * 4),
        };
        for row in fit.rows() {
            back.rgba.extend_from_slice(&canvas.rgba[row]);
        }
        let mut exterior = Vec::with_capacity(canvas.rgba.len() - back.rgba.len());
        for span in fit.outside() {
            exterior.extend_from_slice(&canvas.rgba[span]);
        }
        (
            back,
            Self::Wallpaper {
                fit,
                canvas,
                exterior,
            },
        )
    }

    pub fn glass(&self) -> Option<&Framebuffer> {
        match self {
            Self::Glass(g) => Some(g),
            _ => None,
        }
    }

    /// Finish in screen coordinates. The previous canvas remains valid outside
    /// the supplied regions. The first frame and lighting changes repaint it all.
    pub fn update<'a>(
        &'a mut self,
        frame: &'a mut Framebuffer,
        cycle: &Cycle,
        regions: &mut [Rect],
    ) -> &'a mut Framebuffer {
        let Self::Wallpaper {
            fit,
            canvas,
            exterior,
        } = self
        else {
            return frame;
        };
        debug_assert_eq!(fit.size, (frame.w, frame.h));

        let full = regions == [Rect::full(frame)];
        if full {
            // Always start from the original colors, even halfway through dusk.
            let mut source = exterior.as_slice();
            for span in fit.outside() {
                let (pixels, rest) = source.split_at(span.len());
                let dst = &mut canvas.rgba[span];
                dst.copy_from_slice(pixels);
                cycle.shade(dst);
                source = rest;
            }
            debug_assert!(source.is_empty());
        }

        let (x, y) = fit.offset;
        for rect in regions.iter_mut() {
            let local = *rect;
            rect.left += x;
            rect.right += x;
            rect.top += y;
            rect.bottom += y;
            for (src, dst) in local.rows(frame.w).zip(rect.rows(canvas.w)) {
                canvas.rgba[dst].copy_from_slice(&frame.rgba[src]);
            }
        }
        if full {
            regions[0] = Rect::full(canvas);
        }
        canvas
    }

    // Full composition from a pristine scene is the reference for pixel tests.
    #[cfg(test)]
    pub fn expand(&self, frame: &mut Framebuffer, cycle: &Cycle) {
        let Self::Wallpaper { fit, canvas, .. } = self else {
            return;
        };
        debug_assert_eq!(fit.size, (frame.w, frame.h));
        let mut rgba = Vec::with_capacity(canvas.rgba.len());
        // Skip the interior of the backdrop. The cage already received its
        // night tint before the clock and interaction guides were painted.
        let mut cursor = 0;
        for (row, src) in fit
            .rows()
            .zip(frame.rgba.chunks_exact(frame.w as usize * 4))
        {
            if row.start > cursor {
                rgba.extend_from_slice(&canvas.rgba[cursor..row.start]);
                cycle.shade(&mut rgba[cursor..]);
            }
            rgba.extend_from_slice(src);
            cursor = row.end;
        }
        rgba.extend_from_slice(&canvas.rgba[cursor..]);
        cycle.shade(&mut rgba[cursor..]);
        *frame = Framebuffer {
            w: canvas.w,
            h: canvas.h,
            rgba,
        };
    }
}

impl Fit {
    // The gaps between cage rows include both side margins. The sentinel
    // covers any remaining pixels below the last row.
    fn outside(&self) -> impl Iterator<Item = std::ops::Range<usize>> {
        let end = self.screen.0 as usize * self.screen.1 as usize * 4;
        self.rows()
            .chain(std::iter::once(end..end))
            .scan(0, |cursor, row| {
                let span = *cursor..row.start;
                *cursor = row.end;
                Some(span)
            })
            .filter(|span| !span.is_empty())
    }

    fn rows(&self) -> impl Iterator<Item = std::ops::Range<usize>> {
        let (x, y) = self.offset;
        (y..y + self.size.1).map(move |line| {
            let start = (line as usize * self.screen.0 as usize + x as usize) * 4;
            start..start + self.size.0 as usize * 4
        })
    }

    fn x_at(&self, x: f64) -> u32 {
        self.offset.0 + (x * self.size.0 as f64 / self.logical.0 as f64).round() as u32
    }

    fn y_at(&self, y: f64) -> u32 {
        self.offset.1 + (y * self.size.1 as f64 / self.logical.1 as f64).round() as u32
    }

    fn supports(&self, canvas: &mut Framebuffer, cage: &CageLayout) {
        let s = self.scale;
        let ceiling = self.y_at(cage.inner.y as f64);
        let mut support = |x: u32, end: u32, radius: f64| {
            let r = (radius * s).round().max(1.) as u32;
            for y in 0..end.min(canvas.h) {
                let start = x.saturating_sub(r);
                for col in start..(x + r).min(canvas.w) {
                    let tone = if col == start { 110 } else { 49 };
                    compose::over(canvas, col, y, tone, tone + 3, tone + 5, 250);
                }
            }
        };
        for p in &cage.placed {
            if p.part_id == "basking_lamp" {
                let (x, _) = p.pose.part_to_cage(p.pose.sw * 0.5 / p.pose.scale, 0.);
                support(self.x_at(x), ceiling, 1.45);
            } else if let Some(x) = p.wall_x {
                support(
                    self.x_at(x),
                    self.y_at((p.pose.top - 2.).max(cage.inner.y as f64)),
                    1.2,
                );
            }
        }
    }

    fn extend(&self, canvas: &mut Framebuffer, cage: &CageLayout, layout: &LayoutLoader) {
        self.supports(canvas, cage);
        let s = self.scale;
        let ox = self.offset.0;
        let inner = cage.inner;
        let left = self.x_at(inner.x as f64);
        let right = self.x_at((inner.x + inner.w) as f64);
        let bottom = self.y_at((inner.y + inner.h) as f64);
        // Continue the local texture under the dock and past each bank. Sample
        // terrain only; never repeat a resident, fixture or user decoration.
        let parts = &layout.parts;
        let Some(sand) = layout
            .current
            .substrate
            .as_ref()
            .and_then(|id| parts.get(id))
        else {
            return;
        };
        let tile_w = (sand.dest_w as f64 * s).round().max(1.) as u32;
        let tile_h = (sand.dest_h as f64 * s).round().max(2.) as u32;
        let pixels =
            compose::scale_rgba_triangle(&sand.rgba, sand.img_w, sand.img_h, tile_w, tile_h);
        let bank = layout.current.bank.as_ref().zip(cage.bank.as_deref());
        let floor_at = |x: f64| {
            let depth = if let Some((profile, (_, pose))) = bank {
                let base = profile.sand_px.unwrap_or(sand.dest_h) as f64;
                (base + profile.height_at(x, inner.w as f64)).min(pose.sh)
            } else {
                sand.dest_h as f64
            };
            (inner.y + inner.h) as f64 - depth
        };
        let band = (tile_h / 3).max(1);
        // Follow the slope below the visible floor, so the darker sand under
        // the crest does not end in a straight line above the taskbar.
        let columns: Vec<_> = (0..canvas.w)
            .map(|x| {
                let local = ((x as f64 + 0.5 - left as f64) / s).clamp(0., inner.w as f64);
                self.y_at(floor_at(local))
            })
            .collect();
        for y in columns.iter().copied().min().unwrap_or(bottom)..canvas.h {
            for (x, &top) in columns.iter().enumerate() {
                let x = x as u32;
                if y < top || (y < bottom && (left..right).contains(&x)) {
                    continue;
                }
                let depth = y - top;
                let (ty, shift) = if depth < tile_h / 2 {
                    (depth, 0)
                } else {
                    (tile_h / 2 + (depth - tile_h / 2) % band, depth / band * 79)
                };
                let i = ((ty * tile_w + (x + shift) % tile_w) * 4) as usize;
                let mut rgb = [pixels[i], pixels[i + 1], pixels[i + 2]];
                if let Some((_, (_, pose))) = bank {
                    BankSpec::shade(&mut rgb, depth as f64, pose.sh * s);
                }
                compose::over(canvas, x, y, rgb[0], rgb[1], rgb[2], pixels[i + 3]);
            }
        }
        for (is_left, start, end, room) in [
            (true, 0, left, ox),
            (
                false,
                right,
                self.screen.0,
                self.screen.0 - ox - self.size.0,
            ),
        ] {
            let sample = if is_left { 0.5 } else { inner.w as f64 - 0.5 };
            let floor = floor_at(sample);
            let wet = cage.water_alpha > 0 && cage.depth_at(inner.x as f64 + sample, floor) > 1.;
            let top = self.y_at(floor);
            if wet {
                let (r, g, b, _) =
                    compose::parse_hex(&cage.water_fill).unwrap_or((90, 160, 170, 255));
                let line = self.y_at(cage.waterline);
                for y in line..top {
                    for x in start..end {
                        compose::over(
                            canvas,
                            x,
                            y,
                            r,
                            g,
                            b,
                            if y == line {
                                cage.water_alpha.saturating_add(50).min(120)
                            } else {
                                cage.water_alpha
                            },
                        );
                    }
                }
            }
            if (room as f64) < 24. * s {
                continue;
            }
            let name = match (wet, is_left) {
                (true, _) => "reed_clump",
                (false, true) => "aloe",
                (false, false) => "mopani_stump",
            };
            let Some(part) = parts.get(name) else {
                continue;
            };
            let scale = s
                .min((end - start) as f64 / part.dest_w as f64)
                .min(top as f64 / part.dest_h as f64);
            if scale <= 0. {
                continue;
            }
            let sw = part.dest_w as f64 * scale;
            let sh = part.dest_h as f64 * scale;
            let pose = Pose {
                left: if is_left {
                    end as f64 - sw
                } else {
                    start as f64
                },
                top: top as f64 - sh * 0.94,
                sw,
                sh,
                scale,
                flip_x: !is_left,
                angle_deg: 0.,
            };
            compose::blit_placed_prop(canvas, part, pose, 1., 1., false);
        }
    }
}
