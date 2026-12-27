//! AppKit screen selection and the temporary wallpaper frame.
use super::*;
use vivarium::wallpaper::{Display, off, title};

// NSScreenNumber identifies a display in the current session. Persist the
// corresponding display UUID so a new screen order survives a relaunch.
fn display_id(number: u32) -> String {
    use std::ffi::c_void;
    #[link(name = "ColorSync", kind = "framework")]
    unsafe extern "C" {
        fn CGDisplayCreateUUIDFromDisplayID(id: u32) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFUUIDCreateString(alloc: *const c_void, uuid: *const c_void) -> *mut NSString;
        fn CFRelease(object: *mut c_void);
    }
    unsafe {
        let uuid = CGDisplayCreateUUIDFromDisplayID(number);
        if !uuid.is_null() {
            // A created CFString transfers its +1 retain to the bridged NSString.
            let text = Retained::from_raw(CFUUIDCreateString(std::ptr::null(), uuid));
            CFRelease(uuid.cast_mut());
            if let Some(text) = text {
                return text.to_string();
            }
        }
    }
    number.to_string()
}

fn displays() -> Vec<Display> {
    NSScreen::screens(MainThreadMarker::new().unwrap())
        .iter()
        .filter_map(|screen| {
            let device = screen
                .deviceDescription()
                .objectForKey(&NSString::from_str("NSScreenNumber"))?;
            let number = device
                .downcast_ref::<objc2_foundation::NSNumber>()?
                .unsignedIntValue();
            let frame = screen.frame();
            let area = screen.visibleFrame();
            let dpi = screen.backingScaleFactor().max(1.);
            let px = |n: f64| (n * dpi).round() as u32;
            let width = px(frame.size.width);
            let height = px(frame.size.height);
            let left = px(area.origin.x - frame.origin.x);
            let top = px(frame.origin.y + frame.size.height - area.origin.y - area.size.height);
            let w = px(area.size.width).min(width.saturating_sub(left));
            let h = px(area.size.height).min(height.saturating_sub(top));
            let name = screen.localizedName();
            (w > 0 && h > 0).then(|| Display {
                id: display_id(number),
                label: format!("{name} ({width} × {height})"),
                origin: (frame.origin.x, frame.origin.y),
                size: (width, height),
                work: [left, top, w, h],
                dpi,
            })
        })
        .collect()
}

pub(super) fn refresh_menu(item: &NSMenuItem, app: &AppState, handler: &MenuDelegate) {
    let mt = handler.mtm();
    let ja = app.lang == "ja";
    let menu = NSMenu::new(mt);
    menu.setAutoenablesItems(false);
    let selected = app.vivarium.as_ref().and_then(|v| v.wallpaper.selected());
    let add = |name: &str, id: Option<&str>| unsafe {
        let entry = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mt),
            &NSString::from_str(name),
            Some(objc2::sel!(selectWallpaper:)),
            &NSString::from_str(""),
        );
        entry.setTarget(Some(handler));
        if let Some(value) = id {
            entry.setRepresentedObject(Some(&NSString::from_str(value)));
        }
        entry.setState((selected == id) as isize);
        menu.addItem(&entry);
    };
    add(off(ja), None);
    for (i, screen) in displays().iter().enumerate() {
        add(&format!("{}  {}", i + 1, screen.label), Some(&screen.id));
    }
    item.setTitle(&NSString::from_str(title(ja)));
    item.setSubmenu(Some(&menu));
    item.setEnabled(app.editor.is_none() && app.vivarium.is_some());
}

impl VivariumWindow {
    pub(super) fn refresh_wallpaper(&mut self) {
        if !self.wallpaper.active() && self.wallpaper.selected().is_none() {
            return;
        }
        let origin = self.panel.frame().origin;
        if let Some(next) = self
            .wallpaper
            .refresh(&mut self.cfg, (origin.x, origin.y), displays)
        {
            self.set_presentation(next);
        }
    }

    pub(super) fn suspend_wallpaper(&mut self) {
        if let Some(origin) = self.wallpaper.suspend(&mut self.cfg) {
            self.set_presentation(origin);
        }
    }

    fn set_presentation(&mut self, origin: (f64, f64)) {
        let active = self.wallpaper.active();
        let size = if let Some(fit) = self.wallpaper.fit {
            NSSize::new(
                fit.screen.0 as f64 / self.cfg.backing_scale,
                fit.screen.1 as f64 / self.cfg.backing_scale,
            )
        } else {
            let (w, h) = self.cfg.point_size();
            NSSize::new(w, h)
        };
        let mut rect = NSRect::new(NSPoint::new(origin.0, origin.1), size);
        if !active {
            let screens = NSScreen::screens(MainThreadMarker::new().unwrap());
            if !screens.iter().any(|s| {
                let r = s.visibleFrame();
                origin.0 < r.origin.x + r.size.width
                    && origin.0 + size.width > r.origin.x
                    && origin.1 < r.origin.y + r.size.height
                    && origin.1 + size.height > r.origin.y
            }) && let Some(screen) = screens.firstObject()
            {
                rect.origin = screen.visibleFrame().origin;
            }
        }
        self.temporary_normal = false;
        let mut behavior = self.panel.collectionBehavior();
        behavior.set(NSWindowCollectionBehavior::Stationary, active);
        self.panel.setCollectionBehavior(behavior);
        apply_vivarium_z(&self.panel, self.cfg.z_order);
        self.image_view.setImage(None);
        self.panel.setFrame_display(rect, false);
        self.image_view.setFrameSize(size);
        if !active {
            self.cfg.backing_scale = self.panel.backingScaleFactor().max(1.);
        }
        self.hover = Default::default();
        self.panel.setAlphaValue(1.);
        self.presented = None;
        self.residents.cancel();
        self.resident_pointer = None;
        self.layer_back = None;
        self.layer_glass = None;
        self.layer_shelter = None;
        self.layer_prop_front = None;
        self.light = DragLight::Off;
        self.dirty = true;
    }
}
