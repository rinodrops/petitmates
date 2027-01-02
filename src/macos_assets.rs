#![cfg(target_os = "macos")]
#![allow(deprecated, non_snake_case, unused_unsafe)]

//! Indexes PNG sizes and anchors and builds Free Roam images on demand.
//!
//! ## Coordinate conventions
//!
//! Manifest x/y values are in **original (unscaled) sprite pixels**, with the
//! sprite origin at the **top-left** corner (matching how image editors report
//! pixel coordinates).
//!
//! The `Anchor` struct stores distances in **scaled display pixels** from the
//! sprite's own origin corners, making panel-position math straightforward:
//!
//! | attachment | anchor.x                              | anchor.y                              |
//! |------------|---------------------------------------|---------------------------------------|
//! | `line_y`   | 0 (unused)                            | distance from **bottom** to foot line |
//! | `line_x`   | distance from **right edge** to wall  | 0 (unused)                            |
//! | `point`    | distance from **left** to attach pt   | distance from **bottom** to attach pt |
//!

use std::cell::RefCell;
use crate::pose_cache::{Cache, Png, Variants};
use std::rc::Rc;
use std::collections::HashMap;
use std::path::Path;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{AnyThread, MainThreadOnly};
use objc2_app_kit::{NSBitmapFormat, NSBitmapImageRep, NSCalibratedRGBColorSpace, NSImage, NSImageView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use crate::coat::Coat;
use crate::manifest::{Attachment, AnimationDef, Manifest, SurfaceConfig};



// ---- Anchor ----

/// Attachment point for a sprite, in scaled display pixels.
/// See module-level docs for the coordinate conventions.
#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    /// Horizontal component (meaning depends on attachment type).
    pub x: f64,
    /// Vertical component (meaning depends on attachment type).
    pub y: f64,
}

// ---- SpriteAssets ----

/// Each species owns its original pixels. Pets hold the only strong references
/// to custom variants, so removing the last matching pet frees its images.
pub struct SpriteAssets {
    scale: f64,
    variants: Variants<Self>,
    images: RefCell<Cache<(String, bool), Retained<NSImage>>>,
    anchors: HashMap<String, Anchor>,
    pub cage: crate::vivarium::sprites::CageSprites,
    pub canonical_width: f64,
    pub animations: HashMap<String, AnimationDef>,
    pub gestures: bool,
    pub turtle_motion: bool,
    pub dragon_motion: bool,
    pub feet: HashMap<String, f64>,
    pub surfaces: SurfaceConfig,
}

impl SpriteAssets {
    /// Load every sprite listed in `manifest` from `char_dir/sprite/`.
    /// Returns `None` if any listed sprite file is missing or unreadable.
    pub fn load(
        char_dir: &Path,
        manifest: &Manifest,
        display_width: f64,
    ) -> Option<Self> {
        Self::load_coated(char_dir, manifest, display_width, None)
    }

    /// Load sprites, optionally recolored by `coat`.
    pub fn load_coated(
        char_dir: &Path,
        manifest: &Manifest,
        display_width: f64,
        coat: Option<crate::coat::Coat>,
    ) -> Option<Self> {
        let scale = display_width / manifest.canonical_width.max(1.0);
        let sprite_dir = char_dir.join("sprite");


        let mut anchors = HashMap::new();
        let mut native = HashMap::new();

        for (name, info) in &manifest.sprites {
            // Reject names that could escape the sprite directory (groundwork
            // for untrusted `.pmate` manifests).
            if !crate::manifest::is_safe_asset_name(name) {
                eprintln!("[assets] rejecting unsafe sprite name: {name:?}");
                return None;
            }
            let path = sprite_dir.join(format!("{name}.png"));
            let png = Png::read(std::fs::read(path).ok()?)?;
            let anchor = compute_anchor(info.x, info.y, png.size.1 as f64, scale, &info.attachment);
            native.insert(name.clone(), png);
            anchors.insert(name.clone(), anchor);
        }

        Some(SpriteAssets {
            images: RefCell::default(),
            scale,
            variants: Variants::default(),
            anchors,
            cage: crate::vivarium::sprites::CageSprites::new(native, coat),
            canonical_width: manifest.canonical_width,
            animations: manifest.playable_animations(),
            gestures: manifest.has_gestures(),
            turtle_motion: manifest.has_turtle_motion(),
            dragon_motion: manifest.has_dragon_motion(),
            feet: manifest.feet(),
            surfaces: manifest.surfaces.clone(),
        })
    }

    pub(crate) fn width(&self) -> f64 {
        (self.scale * self.canonical_width.max(1.)).round()
    }

    pub(crate) fn resized(self: &Rc<Self>, width: f64) -> Rc<Self> {
        if width == self.width() { return self.clone(); }
        Rc::new(self.copy_style(width, self.cage.coat()))
    }

    /// Share the compressed sources and defer rasterization to the first use.
    pub(crate) fn styled(self: &Rc<Self>, width: f64, coat: Option<Coat>) -> Rc<Self> {
        let Some(coat) = coat.filter(|c| !c.is_original()) else { return self.resized(width) };
        self.variant(width, coat, || Some(self.copy_style(width, Some(coat))))
    }

    fn copy_style(&self, width: f64, coat: Option<Coat>) -> Self {
        let scale = width / self.canonical_width.max(1.);
        let mut anchors = self.anchors.clone();
        for anchor in anchors.values_mut() {
            anchor.x *= scale / self.scale;
            anchor.y *= scale / self.scale;
        }
        Self {
            scale,
            images: RefCell::default(),
            variants: Variants::default(),
            anchors,
            cage: self.cage.recolored(coat),
            canonical_width: self.canonical_width,
            animations: self.animations.clone(),
            gestures: self.gestures,
            turtle_motion: self.turtle_motion,
            dragon_motion: self.dragon_motion,
            feet: self.feet.clone(),
            surfaces: self.surfaces.clone(),
        }
    }

    fn variant(
        self: &Rc<Self>,
        width: f64,
        coat: Coat,
        load: impl FnOnce() -> Option<Self>,
    ) -> Rc<Self> {
        self.variants.get(self, width, coat, load)
    }

    pub fn image(&self, name: &str, mirror: bool) -> Option<Retained<NSImage>> {
        let key = (name.to_string(), mirror);
        if let Some(hit) = self.images.borrow_mut().get(&key) {
            return Some(hit);
        }
        let image = if mirror {
            let base = self.image(name, false)?;
            unsafe { make_mirrored_image(&base) }
        } else {
            let rgba = self.cage.pixels(name)?;
            let source = bitmap_image(rgba.width(), rgba.height(), &rgba)?;
            scale_image(&source, self.scale)
        };
        // Reserve a 2x backing store for AppKit's point-sized image.
        let size = image.size();
        let bytes = (size.width * size.height * 16.).ceil() as usize;
        self.images.borrow_mut().insert(key, image.clone(), bytes);
        Some(image)
    }

    /// Returns the anchor for `name`, or `None` if not loaded.
    pub fn anchor(&self, name: &str) -> Option<Anchor> {
        self.anchors.get(name).copied()
    }

    pub fn dimensions(&self, name: &str) -> Option<NSSize> {
        let (w, h) = self.cage.dimensions(name)?;
        Some(NSSize::new(w as f64 * self.scale, h as f64 * self.scale))
    }

    pub fn size(&self, name: &str) -> (f64, f64) {
        self.dimensions(name).map(|s| (s.width, s.height)).unwrap_or((150., 150.))
    }
}

// ---- Image helpers ----

fn bitmap_image(w: u32, h: u32, rgba: &[u8]) -> Option<Retained<NSImage>> {
    let (width, height) = (w as isize, h as isize);
    assert_eq!(rgba.len(), w as usize * h as usize * 4);
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), width, height,
            8, 4, true, false, NSCalibratedRGBColorSpace,
            NSBitmapFormat::AlphaNonpremultiplied, width * 4, 32,
        )
    }?;
    let pixels = rep.bitmapData();
    if pixels.is_null() {
        return None;
    }
    // With no input planes AppKit owns the buffer, sized to the requested stride and height.
    unsafe { std::ptr::copy_nonoverlapping(rgba.as_ptr(), pixels, rgba.len()) };
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(width as f64, height as f64));
    image.addRepresentation(&rep);
    Some(image)
}

/// Return a new NSImage scaled uniformly by `scale`.
pub fn scale_image(src: &NSImage, scale: f64) -> Retained<NSImage> {
    let orig = unsafe { src.size() };
    let sz = NSSize::new(orig.width * scale, orig.height * scale);
    unsafe {
        let dst = NSImage::initWithSize(NSImage::alloc(), sz);
        dst.lockFocus();
        src.drawInRect(NSRect::new(NSPoint::ZERO, sz));
        dst.unlockFocus();
        dst
    }
}

/// Create a horizontally-flipped copy of `src` using NSAffineTransform.
unsafe fn make_mirrored_image(src: &NSImage) -> Retained<NSImage> {
    let sz = src.size();
    let dst = NSImage::initWithSize(NSImage::alloc(), sz);
    dst.lockFocus();

    // Apply horizontal-flip transform via NSAffineTransform
    let tf_cls = AnyClass::get(c"NSAffineTransform").expect("NSAffineTransform not found");
    let tf: *mut AnyObject = msg_send![tf_cls, transform];
    let _: () = msg_send![tf, translateXBy: sz.width yBy: 0.0f64];
    let _: () = msg_send![tf, scaleXBy: -1.0f64 yBy: 1.0f64];
    let _: () = msg_send![tf, concat];

    src.drawInRect(NSRect::new(NSPoint::ZERO, sz));
    dst.unlockFocus();
    dst
}

/// Build a single-image `NSImageView` sized to `image`.
/// The `mt` token is required by AppKit's main-thread checks.
pub fn make_image_view(image: &NSImage, mt: MainThreadMarker) -> Retained<NSImageView> {
    let iv = empty_image_view(image.size(), mt);
    iv.setImage(Some(image));
    iv
}

pub fn empty_image_view(sz: NSSize, mt: MainThreadMarker) -> Retained<NSImageView> {
    unsafe {
        let iv = NSImageView::initWithFrame(
            NSImageView::alloc(mt),
            NSRect::new(NSPoint::ZERO, sz),
        );
        // Keep per-pixel alpha (default bezel/background would look opaque).
        let _: () = msg_send![&*iv, setImageFrameStyle: 0u64];
        iv.setWantsLayer(true);
        iv
    }
}

// ---- Anchor helpers ----

fn compute_anchor(
    x_orig: Option<f64>,
    y_orig: Option<f64>,
    sprite_h_orig: f64,
    scale: f64,
    attachment: &Attachment,
) -> Anchor {
    match attachment {
        Attachment::LineY => {
            // foot line: y_orig pixels from the top → convert to distance from bottom
            let y = (sprite_h_orig - y_orig.unwrap_or(0.0)) * scale;
            Anchor { x: 0.0, y }
        }
        Attachment::LineX => {
            // wall grip: x_orig pixels from the left
            let x = x_orig.unwrap_or(0.0) * scale;
            Anchor { x, y: 0.0 }
        }
        Attachment::Point => {
            let x = x_orig.unwrap_or(0.0) * scale;
            let y = (sprite_h_orig - y_orig.unwrap_or(0.0)) * scale;
            Anchor { x, y }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizing_and_sharing_colored_pets_need_no_appkit_images() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/bearded_dragon");
        let mut manifest = crate::manifest::load(&dir).unwrap();
        manifest.sprites.retain(|name, _| name == "s-stand");
        let load = |w| SpriteAssets::load(&dir, &manifest, w);
        let base = Rc::new(load(150.).unwrap());
        let (w, h) = base.cage.native_size("s-stand");
        let scale = 150. / manifest.canonical_width;
        assert_eq!(base.size("s-stand"), (w * scale, h * scale));
        assert!(base.anchor("s-stand").is_some());
        assert_eq!(base.images.borrow().len(), 0);

        let initial = base.anchor("s-stand").unwrap();
        for width in [80., 150., 300.] {
            let styled = base.styled(width, Some(Coat::WhiteSand));
            assert_eq!(styled.width(), width);
            assert_eq!(styled.cage.native_size("s-stand"), (w,h));
            assert_eq!(styled.cage.coat(), Some(Coat::WhiteSand));
            assert_eq!(styled.images.borrow().len(), 0);
            assert!((styled.anchor("s-stand").unwrap().y - initial.y * width / 150.).abs() < 1e-6);
        }
        let red = Coat::Dragon { hue: 0. };
        let a = base.variant(150., red, || load(150.));
        let b = base.variant(150., red, || panic!("duplicate load"));
        assert!(Rc::ptr_eq(&a, &b));
        let other = base.variant(150., Coat::WhiteSand, || load(150.));
        assert!(!Rc::ptr_eq(&a, &other));
        let small = base.variant(80., red, || load(80.));
        assert!(!Rc::ptr_eq(&a, &small));
        let weak = Rc::downgrade(&a);
        drop((a, b));
        assert!(weak.upgrade().is_none());
        assert!(Rc::ptr_eq(&base, &base.variant(150., red, || None)));
    }
}
