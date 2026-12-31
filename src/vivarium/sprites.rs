use std::{cell::RefCell, collections::HashMap, rc::Rc};

type CachedPose = (u32, u32, Rc<[u8]>, f64, f64);

#[derive(Default)]
pub struct CageSprites {
    pub native: HashMap<String, (u32, u32, Vec<u8>)>,
    cage: RefCell<HashMap<(String, bool, u32, u32, i16), CachedPose>>,
}

impl CageSprites {
    pub fn new(native: HashMap<String, (u32, u32, Vec<u8>)>) -> Self {
        Self {
            native,
            ..Default::default()
        }
    }

    /// Native PNG size in source pixels.
    pub fn native_size(&self, name: &str) -> (f64, f64) {
        self.native
            .get(name)
            .map(|(w, h, _)| (*w as f64, *h as f64))
            .unwrap_or((512.0, 512.0))
    }

    /// Cage blit source: native PNG scaled once to `dw×dh`, then rotated by a
    /// permitted `angle_id` about the foot. Cache key includes the angle.
    pub fn cage_rgba(
        &self,
        name: &str,
        mirror: bool,
        dw: u32,
        dh: u32,
        angle: crate::vivarium::AngleId,
    ) -> Option<CachedPose> {
        let key = (name.to_string(), mirror, dw, dh, angle.deg());
        {
            let cache = self.cage.borrow();
            if let Some(v) = cache.get(&key) {
                return Some(v.clone());
            }
        }
        let (sw, sh, src) = self.native.get(name)?;
        let mut scaled = crate::vivarium::scale_rgba_triangle(src, *sw, *sh, dw, dh);
        if mirror {
            scaled = crate::vivarium::mirror_rgba(&scaled, dw, dh);
        }
        let (w, h, rgba, fx, fy) = if angle == crate::vivarium::AngleId::Overturned {
            // Keep the lower edge on the landing when a turtle rocks onto its shell.
            let n = scaled.len();
            for i in (0..n / 2).step_by(4) {
                for c in 0..4 {
                    scaled.swap(i + c, n - 4 - i + c);
                }
            }
            (dw, dh, scaled, dw as f64 * 0.5, dh as f64)
        } else {
            crate::vivarium::rotate_rgba_about_foot(&scaled, dw, dh, angle.rad())
        };
        // The authored wall poses reach to the left. Keep their hands on
        // the trunk instead of centering the whole animal over the bark.
        let fx = if name.starts_with("s-hang-wall-") {
            w as f64 * if mirror { 0.90 } else { 0.18 }
        } else {
            fx
        };
        let out = (w, h, Rc::<[u8]>::from(rgba), fx, fy);
        // Every resident shares the active cage's pixel scale. Retire all
        // rotations at obsolete sizes of this pose when the scale changes.
        let mut cache = self.cage.borrow_mut();
        cache.retain(|(pose, _, w, h, _), _| pose != name || (*w, *h) == (dw, dh));
        cache.insert(key, out.clone());
        Some(out)
    }
}
