//! Pose masks in the original artwork's pixel coordinates. Only applied at asset load.
use super::{hsv, is_mouth, is_outline};
use image::RgbaImage;

// Ear ellipse, eye center and flank ellipse. The ear's lower edge anchors the accent.
type Ellipse = [i32; 4];
type Pose = (Ellipse, [i32; 2], Ellipse);
fn pose(sprite: &str) -> Option<Pose> {
    Some(match sprite {
        "f-hang-corner" => ([253, 173, 12, 16], [201, 116], [263, 363, 61, 118]),
        "f-lie-sleep" | "f-lie" => ([248, 282, 10, 18], [185, 240], [401, 320, 131, 31]),
        "f-shocked" => ([300, 300, 10, 17], [241, 237], [437, 366, 123, 55]),
        "f-sit" => ([258, 197, 11, 17], [200, 136], [408, 261, 140, 42]),
        "f-stand" => ([243, 167, 11, 17], [182, 107], [393, 231, 140, 42]),
        "s-brake-1" => ([226, 177, 14, 18], [158, 116], [376, 241, 140, 42]),
        "s-brake-2" => ([226, 176, 14, 18], [158, 114], [376, 240, 140, 42]),
        "s-gesture-0" | "s-gesture-1" | "s-gesture-2" | "s-stand-close" => {
            ([228, 173, 14, 18], [164, 110], [378, 237, 140, 42])
        }
        "s-hang-clear" => ([291, 149, 14, 17], [230, 91], [430, 215, 121, 37]),
        "s-hang-corner" => ([241, 170, 14, 17], [178, 121], [251, 360, 61, 118]),
        "s-hang-down-0" | "s-hang-exit-6" => ([268, 179, 14, 16], [202, 122], [278, 369, 61, 118]),
        "s-hang-down-1" => ([266, 178, 14, 16], [200, 122], [276, 368, 61, 118]),
        "s-hang-down-10" | "s-hang-exit-8" => ([274, 178, 14, 16], [207, 124], [284, 368, 61, 118]),
        "s-hang-down-11" | "s-hang-exit-7" => ([271, 179, 14, 16], [205, 123], [281, 369, 61, 118]),
        "s-hang-down-2" | "s-hang-exit-16" | "s-hang-exit-4" => {
            ([265, 178, 14, 16], [200, 122], [275, 368, 61, 118])
        }
        "s-hang-down-3" | "s-hang-exit-15" | "s-hang-exit-3" => {
            ([267, 177, 14, 16], [202, 121], [277, 367, 61, 118])
        }
        "s-hang-down-4" | "s-hang-exit-14" | "s-hang-exit-2" => {
            ([271, 177, 14, 16], [206, 120], [281, 367, 61, 118])
        }
        "s-hang-down-5" | "s-hang-exit-1" | "s-hang-exit-13" => {
            ([275, 177, 14, 16], [211, 120], [285, 367, 61, 118])
        }
        "s-hang-down-6" => ([278, 178, 14, 16], [215, 120], [288, 368, 61, 118]),
        "s-hang-down-7" | "s-hang-exit-11" => ([280, 178, 14, 16], [216, 121], [290, 368, 61, 118]),
        "s-hang-down-8" | "s-hang-exit-10" => ([279, 178, 14, 16], [214, 122], [289, 368, 61, 118]),
        "s-hang-down-9" | "s-hang-exit-9" => ([277, 178, 14, 16], [210, 123], [287, 368, 61, 118]),
        "s-hang-entry-0" | "s-hang-entry-12" => {
            ([272, 181, 14, 16], [214, 117], [282, 371, 61, 118])
        }
        "s-hang-entry-1" | "s-hang-entry-13" | "s-hang-entry-14" | "s-hang-entry-2"
        | "s-hang-wall-1" | "s-hang-wall-2" => {
            ([270, 180, 14, 16], [213, 116], [280, 370, 61, 118])
        }
        "s-hang-entry-10" => ([278, 181, 14, 16], [219, 118], [288, 371, 61, 118]),
        "s-hang-entry-11" | "s-hang-wall-11" => {
            ([274, 181, 14, 16], [217, 118], [284, 371, 61, 118])
        }
        "s-hang-entry-15" | "s-hang-entry-3" | "s-hang-wall-3" => {
            ([272, 179, 14, 16], [215, 115], [282, 369, 61, 118])
        }
        "s-hang-entry-16" | "s-hang-entry-4" => {
            ([276, 179, 14, 16], [220, 114], [286, 369, 61, 118])
        }
        "s-hang-entry-5" => ([281, 179, 14, 16], [226, 114], [291, 369, 61, 118]),
        "s-hang-entry-6" | "s-hang-wall-6" => ([284, 180, 14, 16], [229, 114], [294, 370, 61, 118]),
        "s-hang-entry-7" | "s-hang-wall-7" => ([285, 180, 14, 16], [229, 115], [295, 370, 61, 118]),
        "s-hang-entry-8" | "s-hang-wall-8" => ([284, 180, 14, 16], [226, 116], [294, 370, 61, 118]),
        "s-hang-entry-9" | "s-hang-wall-9" => ([281, 180, 14, 16], [223, 118], [291, 370, 61, 118]),
        "s-hang-exit-0" | "s-hang-exit-12" => ([279, 178, 14, 16], [215, 120], [289, 368, 61, 118]),
        "s-hang-exit-5" => ([266, 178, 14, 16], [201, 122], [276, 368, 61, 118]),
        "s-hang-hook" => ([272, 170, 14, 17], [221, 105], [282, 360, 61, 118]),
        "s-hang-plant" => ([306, 170, 15, 17], [265, 92], [436, 345, 77, 101]),
        "s-hang-pull" => ([222, 162, 14, 17], [164, 99], [361, 228, 121, 37]),
        "s-hang-sweep" => ([213, 145, 15, 17], [153, 88], [352, 211, 121, 37]),
        "s-hang-wall-0" => ([271, 181, 14, 16], [214, 117], [281, 371, 61, 118]),
        "s-hang-wall-10" => ([278, 181, 14, 16], [218, 118], [288, 371, 61, 118]),
        "s-hang-wall-4" => ([276, 179, 14, 16], [221, 114], [286, 369, 61, 118]),
        "s-hang-wall-5" => ([281, 179, 14, 16], [225, 114], [291, 369, 61, 118]),
        "s-jump" => ([227, 223, 13, 17], [179, 154], [364, 289, 123, 55]),
        "s-lie-sleep" | "s-lie" => ([229, 270, 15, 18], [143, 238], [382, 308, 131, 31]),
        "s-lower" => ([226, 175, 14, 18], [160, 111], [376, 239, 140, 42]),
        "s-pause" => ([226, 175, 14, 18], [159, 110], [376, 239, 140, 42]),
        "s-peek-down" => ([208, 209, 15, 17], [119, 218], [358, 273, 140, 42]),
        "s-push" => ([226, 175, 14, 18], [159, 112], [376, 239, 140, 42]),
        "s-relax-1" => ([229, 270, 15, 18], [144, 237], [382, 308, 131, 31]),
        "s-relax-2" => ([230, 270, 15, 18], [144, 236], [383, 308, 131, 31]),
        "s-relax-3" => ([230, 269, 15, 18], [144, 235], [383, 307, 131, 31]),
        "s-settle" => ([227, 245, 14, 17], [152, 194], [377, 309, 140, 42]),
        "s-sit" => ([234, 197, 14, 17], [163, 136], [384, 261, 140, 42]),
        "s-stand-up" => ([221, 179, 14, 16], [183, 99], [371, 243, 140, 42]),
        "s-stand" => ([226, 173, 14, 18], [163, 109], [376, 237, 140, 42]),
        "s-walk-0" | "s-walk-6" => ([226, 178, 14, 18], [158, 118], [376, 242, 140, 42]),
        "s-walk-1" => ([225, 176, 14, 17], [155, 115], [375, 240, 140, 42]),
        "s-walk-10" => ([229, 175, 13, 17], [163, 113], [379, 239, 140, 42]),
        "s-walk-11" => ([227, 178, 14, 18], [161, 116], [377, 242, 140, 42]),
        "s-walk-2" => ([224, 172, 14, 18], [156, 111], [374, 236, 140, 42]),
        "s-walk-3" => ([224, 172, 14, 18], [158, 110], [374, 236, 140, 42]),
        "s-walk-4" => ([224, 175, 14, 17], [159, 113], [374, 239, 140, 42]),
        "s-walk-5" => ([225, 178, 14, 18], [158, 116], [375, 242, 140, 42]),
        "s-walk-7" => ([227, 176, 14, 17], [158, 115], [377, 240, 140, 42]),
        "s-walk-8" => ([228, 172, 14, 18], [161, 111], [378, 236, 140, 42]),
        "s-walk-9" => ([229, 172, 14, 18], [163, 110], [379, 236, 140, 42]),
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
                let [r, g, b, _] = out[(146, 198)].0;
                assert!(r >= g && g >= b && b > 180);
            }
            n += 1;
        }
        assert_eq!(n, 102);
    }
}
