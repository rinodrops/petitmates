//! Bound AppKit's color conversion to the image views touched by this frame.
use super::*;
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSCalibratedRGBColorSpace, NSImageCacheMode,
};
use vivarium::damage::Rect;

#[derive(Default)]
pub(super) struct Tiles {
    pixels: (u32, u32),
    views: Vec<Tile>,
}

struct Tile {
    rect: Rect,
    view: Retained<NSImageView>,
    rep: Retained<NSBitmapImageRep>,
}

impl Tile {
    fn new(rect: Rect, density: f64, mt: MainThreadMarker) -> Option<Self> {
        let w = (rect.right - rect.left) as isize;
        let h = (rect.bottom - rect.top) as isize;
        let size = NSSize::new(w as f64 / density, h as f64 / density);
        let rep = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(), w, h,
                8, 4, true, false, NSCalibratedRGBColorSpace,
                NSBitmapFormat::empty(), w * 4, 32,
            )
        }?;
        if rep.bitmapData().is_null() {
            return None;
        }
        let image = NSImage::initWithSize(NSImage::alloc(), size);
        image.setCacheMode(NSImageCacheMode::Never);
        rep.setSize(size);
        image.addRepresentation(&rep);
        let view = make_image_view(&image, mt);
        unsafe {
            let _: () = msg_send![&*view, setImageScaling: 1isize];
        }
        Some(Self { rect, view, rep })
    }

    fn paint(&self, fb: &vivarium::Framebuffer, regions: &[Rect]) {
        let w = (self.rect.right - self.rect.left) as usize;
        let h = (self.rect.bottom - self.rect.top) as usize;
        let mut dirty = false;
        for area in regions.iter().filter_map(|r| self.rect.intersection(*r)) {
            // The rep owns tightly packed, 32-bit, premultiplied RGBA.
            // All image updates and AppKit drawing run on the main thread.
            let dst = unsafe { std::slice::from_raw_parts_mut(self.rep.bitmapData(), w * h * 4) };
            let start =
                (area.top - self.rect.top) as usize * w + (area.left - self.rect.left) as usize;
            for (i, row) in area.rows(fb.w).enumerate() {
                let src = &fb.rgba[row];
                write_premul_rgba(&mut dst[4 * (start + i * w)..], src, src.len() / 4);
            }
            dirty = true;
        }
        if dirty {
            unsafe {
                let _: () = msg_send![&*self.view, setNeedsDisplay: true];
            }
        }
    }
}

impl Tiles {
    /// Map shared edges to identical backing pixels, also during a live resize.
    pub(super) fn layout(&self, size: NSSize, density: f64) {
        let (w, h) = self.pixels;
        let edge = |n: u32, total: u32, points: f64| {
            (n as f64 * (points * density).round() / total as f64).round() / density
        };
        for tile in &self.views {
            let r = tile.rect;
            let x = edge(r.left, w, size.width);
            let y = edge(h - r.bottom, h, size.height);
            let width = edge(r.right, w, size.width) - x;
            let height = edge(h - r.top, h, size.height) - y;
            tile.view
                .setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
        }
    }

    pub(super) fn present(
        &mut self,
        parent: &NSImageView,
        fb: &vivarium::Framebuffer,
        regions: &[Rect],
        size: NSSize,
        density: f64,
    ) -> bool {
        if self.pixels != (fb.w, fb.h) {
            let mt = MainThreadMarker::new().unwrap();
            let mut views = Vec::new();
            for y in (0..fb.h).step_by(128) {
                for x in (0..fb.w).step_by(512) {
                    let rect = Rect {
                        left: x,
                        top: y,
                        right: (x + 512).min(fb.w),
                        bottom: (y + 128).min(fb.h),
                    };
                    let Some(tile) = Tile::new(rect, density, mt) else {
                        return false;
                    };
                    tile.paint(fb, &[rect]);
                    views.push(tile);
                }
            }
            for tile in &self.views {
                tile.view.removeFromSuperview();
            }
            self.views = views;
            self.pixels = (fb.w, fb.h);
            self.layout(size, density);
            for tile in &self.views {
                parent.addSubview(&tile.view);
            }
        } else {
            for tile in &self.views {
                tile.paint(fb, regions);
            }
        }
        true
    }
}
