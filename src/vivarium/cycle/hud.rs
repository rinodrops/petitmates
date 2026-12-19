//! The same physical-pixel geometry drives both hit testing and rendering.
use super::text::glass_text;
use super::*;
use crate::vivarium::compose::over;

#[derive(PartialEq)]
pub(super) struct Key {
    size: (u32, u32),
    scale: f64,
    mode: Mode,
    ja: bool,
    minute: Option<NaiveDateTime>,
}
impl Key {
    pub(super) fn new(cfg: &VivariumConfig, mode: Mode, ja: bool, now: NaiveDateTime) -> Self {
        Self {
            size: cfg.pixel_size(),
            scale: cfg.backing_scale,
            mode,
            ja,
            minute: (!cfg.hide_clock)
                .then(|| now.date().and_hms_opt(now.hour(), now.minute(), 0).unwrap()),
        }
    }
}

const MODES: [Mode; 3] = [Mode::Auto, Mode::Day, Mode::Night];

fn geometry((w, h): (u32, u32), dpi: f64) -> (f64, f64, f64) {
    let s = dpi.min(w as f64 / 380.).min(h as f64 / 116.);
    let inset = (w as f64 * 0.025).clamp(13. * dpi, 22. * dpi);
    (w as f64 - inset - 210. * s, inset, s)
}
pub(super) fn hit(cfg: &VivariumConfig, (x, y): (i32, i32)) -> Option<Mode> {
    let (left, top, s) = geometry(cfg.pixel_size(), cfg.backing_scale);
    let (x, y) = ((x as f64 - left) / s, (y as f64 - top) / s);
    if !(0.0..210.).contains(&x) || !(0.0..34.).contains(&y) {
        return None;
    }
    Some(MODES[(x / 70.) as usize])
}

fn rounded(fb: &mut Framebuffer, rect: [f64; 4], radius: f64, color: [u8; 4]) {
    let [x, y, w, h] = rect;
    for row in y as u32..((y + h).ceil() as u32).min(fb.h) {
        for col in x as u32..((x + w).ceil() as u32).min(fb.w) {
            let dx = ((col as f64 + 0.5 - x - w / 2.).abs() - w / 2. + radius).max(0.);
            let dy = ((row as f64 + 0.5 - y - h / 2.).abs() - h / 2. + radius).max(0.);
            let alpha = (radius + 0.5 - dx.hypot(dy)).clamp(0., 1.) * color[3] as f64;
            over(fb, col, row, color[0], color[1], color[2], alpha as u8);
        }
    }
}

fn label(fb: &mut Framebuffer, text: &str, center: (f64, f64), size: f64, ink: [u8; 4]) {
    let (w, h, mask) = glass_text(text, size.round().max(1.) as u32);
    let left = (center.0 - w as f64 / 2.).round() as i32;
    let top = (center.1 - h as f64 / 2.).round() as i32;
    for (i, a) in mask.iter().enumerate() {
        let x = (left + i as i32 % w as i32) as u32;
        let y = (top + i as i32 / w as i32) as u32;
        if x < fb.w && y < fb.h {
            over(
                fb,
                x,
                y,
                ink[0],
                ink[1],
                ink[2],
                (*a as u16 * ink[3] as u16 / 255) as u8,
            );
        }
    }
}

pub(super) fn draw(key: &Key) -> Framebuffer {
    let (w, h) = key.size;
    let (left, top, s) = geometry(key.size, key.scale);
    let digit = (w as f64 * 0.072)
        .clamp(32. * s, 60. * s)
        .min(h as f64 * 0.30);
    let cy = (w as f64 * 0.05 + 16. * s).min(h as f64 * 0.42);
    let h = h.min((cy + digit * 1.9 + 20. * s).ceil() as u32);
    let mut fb = Framebuffer {
        w,
        h,
        rgba: vec![0; w as usize * h as usize * 4],
    };
    rounded(
        &mut fb,
        [left, top, 210. * s, 34. * s],
        14. * s,
        [232, 240, 240, 226],
    );
    let names = if key.ja {
        ["自動", "日中", "夜間"]
    } else {
        ["Auto", "Day", "Night"]
    };
    for (i, mode) in MODES.into_iter().enumerate() {
        let x = left + i as f64 * 70. * s;
        if mode == key.mode {
            rounded(
                &mut fb,
                [x + 2. * s, top + 3. * s, 66. * s, 28. * s],
                11. * s,
                [255; 4],
            );
        }
        let center = (x + 35. * s, top + 17. * s);
        let offset = if i == 0 { 0. } else { 9. * s };
        if i != 0 {
            let (symbol, ink) = if i == 1 {
                ("☀", [194, 108, 14, 255])
            } else {
                ("☾", [42, 80, 154, 255])
            };
            label(
                &mut fb,
                symbol,
                (center.0 - 18. * s, center.1),
                17. * s,
                ink,
            );
        }
        label(
            &mut fb,
            names[i],
            (center.0 + offset, center.1),
            13. * s,
            [24, 42, 54, 255],
        );
    }
    if let Some(local) = key.minute {
        let date = if key.ja {
            let day = ["月", "火", "水", "木", "金", "土", "日"]
                [local.weekday().num_days_from_monday() as usize];
            format!("{}月{}日（{day}）", local.month(), local.day())
        } else {
            local.format("%a, %b %-d").to_string()
        };
        let cx = w as f64 * 0.042 + digit * 1.35;
        let mid = cy + digit * 0.68;
        let radius = digit * 2.;
        for y in 0..h {
            for x in 0..w.min((cx + radius) as u32) {
                let d = ((x as f64 - cx) / radius).powi(2)
                    + ((y as f64 - mid) / (radius * 0.59)).powi(2);
                if d < 1. {
                    over(&mut fb, x, y, 0, 23, 45, (86. * (1. - d)) as u8);
                }
            }
        }
        let ink = [249, 252, 255, 217];
        label(
            &mut fb,
            &date,
            (cx, cy + 8. * s),
            (digit * 0.28).clamp(11. * s, 15. * s),
            ink,
        );
        label(
            &mut fb,
            &local.format("%H:%M").to_string(),
            (cx, cy + 18. * s + digit * 0.56),
            digit,
            ink,
        );
    }
    fb
}

#[test]
fn buttons_use_the_same_geometry_at_each_scale() {
    for dpi in [1., 1.5, 2.] {
        for zoom in [0.25, 0.65, 1.5] {
            let cfg = VivariumConfig {
                backing_scale: dpi,
                display_scale: zoom,
                ..Default::default()
            };
            let (x, y, s) = geometry(cfg.pixel_size(), dpi);
            for (i, mode) in MODES.into_iter().enumerate() {
                assert_eq!(
                    hit(
                        &cfg,
                        (
                            (x + s * (35. + 70. * i as f64)) as i32,
                            (y + 17. * s) as i32
                        )
                    ),
                    Some(mode)
                );
            }
            assert_eq!(hit(&cfg, (0, 0)), None);
        }
    }
}

#[test]
fn manual_night_keeps_real_time_and_disabling_clock_removes_minute_updates() {
    let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 16)
        .unwrap()
        .and_hms_opt(14, 25, 0)
        .unwrap();
    let mut cfg = VivariumConfig::default();
    let key = Key::new(&cfg, Mode::Night, true, now);
    assert_eq!(key.minute, Some(now));
    assert!(key == Key::new(&cfg, Mode::Night, true, now + chrono::Duration::seconds(50)));
    cfg.hide_clock = true;
    let hidden = Key::new(&cfg, Mode::Night, true, now);
    assert_eq!(hidden.minute, None);
    assert!(hidden == Key::new(&cfg, Mode::Night, true, now + chrono::Duration::minutes(1)));
}
