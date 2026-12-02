//! Visual feedback for the object that owns a modified drag.
use crate::vivarium::Framebuffer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragLight {
    #[default]
    Off,
    Hover,
    Held,
    Landing,
}

impl DragLight {
    pub fn brightness(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Hover => 38,
            Self::Held => 78,
            Self::Landing => 102,
        }
    }

    /// Paint just the perimeter, in display points. This runs after residents
    /// and water have been composited and never changes the walking surfaces.
    pub fn paint_rim(self, fb: &mut Framebuffer, backing: f64) {
        if self == Self::Off || fb.w < 2 || fb.h < 2 {
            return;
        }
        let held = self != Self::Hover;
        let width = ((if held { 3.0 } else { 1.5 }) * backing).round() as u32;
        let width = width.max(1).min(fb.w / 2).min(fb.h / 2);
        for inset in 0..width {
            let color = if inset == width - 1 {
                if held {
                    [225, 163, 78, 255]
                } else {
                    [203, 173, 120, 205]
                }
            } else if held {
                [255, 244, 197, 255]
            } else {
                [255, 246, 216, 215]
            };
            let mut set = |x, y| {
                let i = ((y * fb.w + x) * 4) as usize;
                fb.rgba[i..i + 4].copy_from_slice(&color);
            };
            for x in inset..fb.w - inset {
                set(x, inset);
                set(x, fb.h - 1 - inset);
            }
            for y in inset + 1..fb.h - 1 - inset {
                set(inset, y);
                set(fb.w - 1 - inset, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rim_feedback_preserves_the_glass_interior_at_every_density() {
        for backing in [1., 1.5, 2.] {
            let original = Framebuffer {
                w: 72,
                h: 48,
                rgba: vec![0; 72 * 48 * 4],
            };
            let mut previous_width = 0;
            for light in [DragLight::Off, DragLight::Hover, DragLight::Held] {
                let mut frame = original.clone();
                light.paint_rim(&mut frame, backing);
                let center_row = &frame.rgba[24 * 72 * 4..25 * 72 * 4];
                let width = center_row.chunks_exact(4).take_while(|p| p[3] > 0).count();
                assert_eq!(&center_row[36 * 4..37 * 4], &[0; 4]);
                if light == DragLight::Off {
                    assert_eq!(frame.rgba, original.rgba);
                } else {
                    assert!(width > previous_width);
                }
                previous_width = width;
            }
        }
    }
}
