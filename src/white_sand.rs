//! Pose masks in the original artwork's pixel coordinates. Only applied at asset load.
use super::{hsv, is_mouth, is_outline};
use image::RgbaImage;

// Ear ellipse, eye center and flank ellipse. The ear's lower edge anchors the accent.
type Ellipse = [i32; 4];
type Pose = (Ellipse, [i32; 2], Ellipse);
fn pose(sprite: &str) -> Option<Pose> {
    Some(match sprite {
        "f-hang-corner" => ([281, 147, 11, 19], [220, 74], [327, 320, 92, 40]),
        "f-lie-sleep" => ([293, 226, 12, 21], [217, 197], [416, 236, 119, 32]),
        "f-lie" => ([298, 213, 11, 21], [225, 162], [424, 226, 122, 33]),
        "f-shocked" => ([294, 280, 11, 17], [225, 211], [405, 321, 110, 40]),
        "f-sit" => ([254, 142, 11, 19], [192, 73], [366, 213, 101, 37]),
        "f-stand" => ([239, 137, 11, 19], [171, 73], [310, 283, 102, 39]),
        "s-hang-corner" => ([207, 127, 14, 18], [126, 76], [304, 314, 89, 46]),
        "s-hang-wall-0" => ([192, 153, 14, 19], [125, 78], [208, 325, 58, 109]),
        "s-hang-wall-1" => ([214, 137, 15, 19], [138, 81], [206, 323, 58, 112]),
        "s-hang-wall-2" => ([181, 143, 15, 18], [111, 79], [190, 329, 60, 116]),
        "s-jump" => ([197, 176, 15, 19], [161, 74], [312, 294, 110, 48]),
        "s-lie-sleep" => ([239, 236, 16, 21], [142, 212], [381, 250, 132, 34]),
        "s-lie" => ([175, 187, 14, 18], [107, 134], [320, 256, 119, 30]),
        "s-peek-down" => ([221, 177, 15, 18], [126, 155], [360, 159, 126, 43]),
        "s-sit" => ([175, 154, 14, 18], [107, 101], [320, 244, 119, 30]),
        "s-walk-0" => ([175, 122, 14, 18], [107, 69], [320, 188, 119, 30]),
        "s-walk-1" => ([175, 120, 14, 18], [107, 67], [320, 186, 119, 30]),
        "s-walk-2" => ([175, 116, 14, 18], [107, 63], [320, 182, 119, 30]),
        "s-walk-3" => ([175, 114, 14, 18], [107, 61], [320, 180, 119, 30]),
        "s-walk-4" => ([175, 116, 14, 18], [107, 63], [320, 182, 119, 30]),
        "s-walk-5" => ([175, 120, 14, 18], [107, 67], [320, 186, 119, 30]),
        "s-walk-6" => ([175, 122, 14, 18], [107, 69], [320, 188, 119, 30]),
        "s-walk-7" => ([175, 120, 14, 18], [107, 67], [320, 186, 119, 30]),
        "s-walk-8" => ([175, 116, 14, 18], [107, 63], [320, 182, 119, 30]),
        "s-walk-9" => ([175, 114, 14, 18], [107, 61], [320, 180, 119, 30]),
        "s-walk-10" => ([175, 116, 14, 18], [107, 63], [320, 182, 119, 30]),
        "s-walk-11" => ([175, 120, 14, 18], [107, 67], [320, 186, 119, 30]),
        "s-stand" => ([175, 121, 14, 18], [107, 68], [320, 227, 119, 30]),
        "s-stand-close" => ([175, 124, 14, 18], [107, 71], [320, 229, 119, 30]),
        "s-stand-up" => ([175, 121, 14, 18], [107, 68], [320, 205, 119, 30]),
        "s-gesture-0" => ([175, 124, 14, 18], [107, 71], [320, 229, 119, 30]),
        "s-gesture-1" => ([175, 124, 14, 18], [107, 71], [320, 229, 119, 30]),
        "s-gesture-2" => ([175, 124, 14, 18], [107, 71], [320, 229, 119, 30]),
        _ => return None,
    })
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
pub(super) fn paint(img: &mut RgbaImage, sprite: &str) {
    let Some((ear, eye, flank)) = pose(sprite) else {
        return;
    };
    let [cx, cy, rx, ry] = ear.map(f64::from);
    let [ex, ey] = eye.map(f64::from);
    let [fx, fy, fw, fh] = flank.map(f64::from);
    for (x, y, px) in img.enumerate_pixels_mut() {
        if px[3] == 0 || is_outline(px) || is_mouth(px) {
            continue;
        }
        let (h, s, v) = hsv(*px);
        if v < 0.22 || !(13.0..=65.).contains(&h) || s < 0.035 {
            continue;
        }
        let x = x as f64;
        let y = y as f64;
        let ellipse =
            |a: f64, b: f64, w: f64, h: f64| (((x - a) / w).powi(2) + ((y - b) / h).powi(2)).sqrt();
        let u = (x - cx - 0.14 * (y - cy)) / rx;
        let t = (y - cy) / ry;
        let d = (u * u + t * t).sqrt();
        if v < 0.68 && (ellipse(ex, ey, 46., 44.) < 1. || d < 1.32 || x < ex - 60. && y < ey + 30.)
        {
            continue;
        }
        let value = ((v - 0.25) / 0.75).clamp(0., 1.);
        let pattern = smooth((s - 0.68) / 0.29);
        let edge = smooth((v - 0.22) / 0.23);
        let side = smooth((1. - ellipse(fx, fy, fw, fh)) / 0.65);
        let chin = smooth((y - cy - 38.) / 39.)
            * smooth((1. - ellipse(cx - 76., cy + 26., 152., 88.)) / 0.43);
        let cheek =
            smooth((1. - ellipse(cx - 28., cy - 34., 30., 18.)) / 0.38) * smooth((s - 0.59) / 0.32);
        let mut c = mix(
            [95., 75., 62.],
            [255., 252., 232.],
            0.78 * value + 0.22 * (1. - s),
        );
        c = mix(
            c,
            mix([105., 87., 73.], [212., 192., 154.], value),
            pattern * 0.86,
        );
        c = mix(
            c,
            mix([89., 80., 74.], [172., 153., 132.], value),
            side * (0.12 + 0.56 * pattern),
        );
        c = mix(
            c,
            [251., 243., 223.],
            (1. - smooth((s - 0.06) / 0.4)) * 0.36 * value,
        );
        c = mix(c, [172., 139., 99.], 0.5 * cheek);
        c = mix(c, [241., 198., 170.], 0.72 * chin);
        let [r, g, b, _] = px.0.map(f64::from);
        c = mix([r, g, b], c, edge);
        let rim = smooth((t - 0.18) / 0.62)
            * smooth((0.72 - u) / 0.81)
            * smooth((1.54 - d) / 0.43)
            * smooth((d - 0.93) / 0.14);
        c = mix(
            c,
            mix([158., 70., 34.], [249., 126., 55.], value),
            0.65 * rim * edge,
        );
        px.0[..3].copy_from_slice(&c.map(|v| v.round() as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{coat_mask, coat_palette};
    #[test]
    fn white_sand_tracks_each_ear_and_preserves_alpha_and_dark_features() {
        let coat = coat_palette::dragon(Some("white_sand"), Some(5.));
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bearded_dragon/sprite");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|s| s != "png") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            let ([cx, cy, _, ry], _, _) = pose(name).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let src = image::load_from_memory(&bytes).unwrap().into_rgba8();
            let mut out = src.clone();
            coat_mask::tint_builtin(&mut out, &bytes, name, coat);
            assert_eq!(
                src[(cx as u32, cy as u32)],
                out[(cx as u32, cy as u32)],
                "{name}"
            );
            assert!(
                src.pixels()
                    .zip(out.pixels())
                    .all(|(a, b)| a[3] == b[3] && (!(is_outline(a) || is_mouth(a)) || a == b))
            );
            assert!(
                (cy + ry..cy + ry + 6).any(|y| {
                    let [r, g, b, _] = out[(cx as u32, y as u32)].0;
                    r > 185 && r.saturating_sub(g) > 40 && g.saturating_sub(b) > 18
                }),
                "{name}"
            );
            if name == "s-stand" {
                assert_eq!(
                    coat_mask::TintPreview::new(&bytes, Some(coat))
                        .unwrap()
                        .render(Some(coat)),
                    out
                );
                let [r, g, b, _] = out[(90, 179)].0;
                assert!(r >= g && g >= b && b > 180);
            }
            n += 1;
        }
        assert_eq!(n, 33);
    }
}
