//! Feedback is decorative. Input and physics always use the original sprite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragLight {
    #[default]
    Off,
    Hover,
    Held,
    Landing,
    Resize(u8, bool),
}

pub fn padding(w: u32, h: u32) -> u32 {
    (w.max(h) / 9).clamp(5, 96)
}

/// Two-pass chamfer distance, in thirds of a pixel. Work is linear in the
/// sprite area even for a high-density display. Cache the result per pose.
pub fn decorate(src: &[u8], w: u32, h: u32, level: DragLight) -> Vec<u8> {
    let pad = padding(w, h) as usize;
    let (w, h) = (w as usize, h as usize);
    let (width, height) = (w + 2 * pad, h + 2 * pad);
    let mut distance = vec![255u8; width * height];
    let mut bounds = (width, height, 0, 0);
    for (i, p) in src.chunks_exact(4).enumerate() {
        if p[3] <= 8 {
            continue;
        }
        let (x, y) = (pad + i % w, pad + i / w);
        bounds = (
            bounds.0.min(x),
            bounds.1.min(y),
            bounds.2.max(x),
            bounds.3.max(y),
        );
        distance[y * width + x] = 0;
    }
    let mut pixels = vec![0; width * height * 4];
    if bounds.0 > bounds.2 {
        return pixels;
    }
    for back in [false, true] {
        for i in width + 1..distance.len() - width - 1 {
            let j = if back { distance.len() - 1 - i } else { i };
            if distance[j] == 0 || j % width == 0 || j % width == width - 1 {
                continue;
            }
            let (prev, side) = if back {
                (j + width, j + 1)
            } else {
                (j - width, j - 1)
            };
            distance[j] = distance[j]
                .min(distance[side].min(distance[prev]).saturating_add(3))
                .min(distance[prev - 1].min(distance[prev + 1]).saturating_add(4));
        }
    }
    let held = matches!(level, DragLight::Held | DragLight::Landing);
    let unit = (w.max(h) as f32 / 115.).clamp(0.9, 7.);
    let toe = bounds.3 as f32;
    let cx = (bounds.0 + bounds.2) as f32 / 2.;
    let rx = (bounds.2 - bounds.0 + 1) as f32 * 0.51;
    let ry = (pad as f32 * 0.56).max(2.);
    for (i, d) in distance.into_iter().enumerate() {
        let (x, y) = (i % width, i / width);
        let p = &mut pixels[i * 4..i * 4 + 4];
        if held && (y as f32 - toe).abs() <= ry + 2. * unit {
            let r = (((x as f32 - cx) / rx).powi(2) + ((y as f32 - toe) / ry).powi(2)).sqrt();
            if r <= 1.13 {
                p.copy_from_slice(if r > 1.04 {
                    &[242, 255, 255, 237]
                } else if r > 0.86 {
                    &[40, 225, 255, 240]
                } else {
                    &[43, 223, 255, 108]
                });
            }
        }
        let r = d as f32 / (3. * unit);
        let radius = if held { 3.2 } else { 1.65 };
        if r <= radius {
            p.copy_from_slice(if !held || r <= 1.45 {
                &[255, 255, 255, 255]
            } else if level == DragLight::Landing {
                &[112, 253, 255, 255]
            } else {
                &[41, 219, 255, 255]
            });
        } else if r < radius + 0.85 {
            p.copy_from_slice(&[10, 47, 68, 179]);
        } else if held && r < radius + 3. && p[3] == 0 {
            p.copy_from_slice(&[40, 222, 255, ((radius + 3. - r) * 31.) as u8]);
        }
        if d == 0 {
            let j = ((y - pad) * w + x - pad) * 4;
            let a = src[j + 3] as u16;
            for k in 0..3 {
                p[k] = ((src[j + k] as u16 * a + 255 * (255 - a)) / 255) as u8
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_moving_pets_get_a_ring() {
        let mut src = vec![0; 100 * 60 * 4];
        src[4 * (50 * 100 + 50)..][..4].copy_from_slice(&[10, 28, 34, 255]);
        src[4 * (40 * 100 + 10) + 3] = 255;
        let pad = padding(100, 60) as usize;
        let at = |x, y| 4 * ((y + pad) * (100 + 2 * pad) + x + pad);
        for level in [DragLight::Hover, DragLight::Held, DragLight::Landing] {
            let buf = decorate(&src, 100, 60, level);
            assert_eq!(&buf[at(50, 50)..][..4], &[10, 28, 34, 255]);
            assert_eq!(buf[at(30, 50) + 3] > 0, level != DragLight::Hover);
            assert_eq!(buf[at(51, 50) + 3], 255);
        }
    }
}
