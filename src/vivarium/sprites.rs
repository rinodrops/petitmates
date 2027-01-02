use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::{
    coat::Coat,
    pose_cache::{Cache, Png},
};

type CachedPose = (u32, u32, Rc<[u8]>, f64, f64);

#[derive(Default)]
pub struct CageSprites {
    sources: HashMap<String, Rc<Png>>,
    coat: Option<Coat>,
    cage: RefCell<Cache<(String, bool, u32, u32, i16), CachedPose>>,
}

impl CageSprites {
    pub fn new(sources: HashMap<String, Rc<Png>>, coat: Option<Coat>) -> Self {
        Self {
            sources,
            coat,
            ..Default::default()
        }
    }

    pub(crate) fn coat(&self) -> Option<Coat> {
        self.coat
    }

    pub(crate) fn recolored(&self, coat: Option<Coat>) -> Self {
        Self::new(self.sources.clone(), coat)
    }

    pub fn dimensions(&self, name: &str) -> Option<(u32, u32)> {
        Some(self.sources.get(name)?.size)
    }

    pub fn native_size(&self, name: &str) -> (f64, f64) {
        let (w, h) = self.dimensions(name).unwrap_or((512, 512));
        (w as f64, h as f64)
    }

    pub fn pixels(&self, name: &str) -> Option<Rc<image::RgbaImage>> {
        self.sources.get(name)?.pixels(name, self.coat)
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
        if let Some(hit) = self.cage.borrow_mut().get(&key) {
            return Some(hit);
        }
        let src = self.pixels(name)?;
        let mut scaled =
            crate::vivarium::scale_rgba_triangle(&src, src.width(), src.height(), dw, dh);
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
        self.cage.borrow_mut().insert(key, out.clone(), out.2.len());
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::AngleId;

    #[test]
    fn rotation_size_and_facing_are_independent_and_reusable() {
        let png =
            Png::read(&include_bytes!("../../assets/pond_turtle/sprite/s-stand.png")[..]).unwrap();
        let set = CageSprites::new([("pose".into(), png)].into(), None);
        let render = |m, w, a| set.cage_rgba("pose", m, w, 48, a).unwrap().2;
        let first = render(false, 90, AngleId::Flat);
        let other = render(true, 90, AngleId::Flat);
        assert_ne!(first, other);
        assert!(!Rc::ptr_eq(&first, &render(false, 90, AngleId::Rise20)));
        for w in 91..100 {
            assert!(!Rc::ptr_eq(&first, &render(false, w, AngleId::Flat)));
        }
        assert!(Rc::ptr_eq(&first, &render(false, 90, AngleId::Flat)));
    }
}
