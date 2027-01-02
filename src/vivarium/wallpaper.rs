//! Device-local presentation of an unchanged vivarium. All offsets use
//! top-left physical pixels except for the platform's native window origin.
use super::{VivariumConfig, ZOrder};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

mod scenery;
pub use scenery::Scenery;

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: String,
    pub label: String,
    pub origin: (f64, f64),
    pub size: (u32, u32),
    pub work: [u32; 4],
    pub dpi: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub screen: (u32, u32),
    pub offset: (u32, u32),
    pub size: (u32, u32),
    scale: f64,
    logical: (u32, u32),
}

impl Display {
    pub fn fit(&self, cfg: &VivariumConfig) -> Fit {
        let [left, top, width, height] = self.work;
        let scale = (width as f64 / cfg.logical_w as f64).min(height as f64 / cfg.logical_h as f64);
        // Use the renderer's exact rounding order, including fractional DPI.
        let mut projected = cfg.clone();
        projected.display_scale = scale / self.dpi;
        projected.backing_scale = self.dpi;
        let (w, h) = projected.pixel_size();
        Fit {
            screen: self.size,
            offset: (left + (width - w) / 2, top + height - h),
            size: (w, h),
            scale,
            logical: (cfg.logical_w, cfg.logical_h),
        }
    }
}

#[derive(Debug)]
struct Window {
    origin: (f64, f64),
    zoom: f64,
    backing: f64,
    z: ZOrder,
}

#[derive(Default)]
pub struct Mode {
    pending_zoom: Option<f64>,
    pending_level: Option<ZOrder>,
    selected: Option<String>,
    original: Option<Window>,
    display: Option<Display>,
    check: Option<Instant>,
    pub fit: Option<Fit>,
}

fn path() -> io::Result<PathBuf> {
    let dir = crate::user_config::app_support_dir()
        .ok_or_else(|| io::Error::other("No application data directory"))?;
    Ok(dir.join("wallpaper.json"))
}

impl Mode {
    pub fn load() -> Self {
        let read = || -> io::Result<Option<String>> {
            Ok(serde_json::from_slice(&std::fs::read(path()?)?)?)
        };
        let selected = match read() {
            Ok(id) => id,
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                eprintln!("Cannot load wallpaper display: {e}");
                None
            }
        };
        Self {
            selected,
            ..Self::default()
        }
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, id: Option<String>) {
        if let Err(e) =
            path().and_then(|file| crate::storage::atomic_write(&file, &serde_json::to_vec(&id)?))
        {
            eprintln!("Cannot save wallpaper display: {e}");
        }
        self.selected = id;
        self.check = None;
    }

    pub fn active(&self) -> bool {
        self.fit.is_some()
    }

    pub fn local(&self, p: (i32, i32)) -> (i32, i32) {
        self.fit
            .map_or(p, |f| (p.0 - f.offset.0 as i32, p.1 - f.offset.1 as i32))
    }

    pub fn contains(&self, local: (i32, i32)) -> bool {
        self.fit.is_none_or(|f| {
            (0..f.size.0 as i32).contains(&local.0) && (0..f.size.1 as i32).contains(&local.1)
        })
    }

    pub fn screen_size(&self, fallback: (u32, u32)) -> (u32, u32) {
        self.fit.map_or(fallback, |f| f.screen)
    }

    /// Fractions of the native frame, measured from its top left.
    pub fn project(&self, cfg: &VivariumConfig, x: f64, y: f64) -> (f64, f64) {
        let (u, v) = (x / cfg.logical_w as f64, y / cfg.logical_h as f64);
        self.fit.map_or((u, v), |f| {
            (
                (f.offset.0 as f64 + u * f.size.0 as f64) / f.screen.0 as f64,
                (f.offset.1 as f64 + v * f.size.1 as f64) / f.screen.1 as f64,
            )
        })
    }

    #[cfg(windows)]
    pub(crate) fn pending(&self) -> bool {
        self.pending_zoom.is_some() || self.pending_level.is_some()
    }

    pub(crate) fn queue(&mut self, zoom: Option<f64>, level: Option<ZOrder>) {
        self.pending_zoom = zoom.or(self.pending_zoom);
        self.pending_level = level.or(self.pending_level);
    }

    /// Only called after a drag, transfer or edit has finished. While in
    /// wallpaper mode the ordinary frame remains the target of the edit.
    pub(crate) fn apply_pending(&mut self, cfg: &mut VivariumConfig) -> bool {
        let zoom = self.pending_zoom.take();
        let level = self.pending_level.take();
        if let Some(saved) = &mut self.original {
            saved.zoom = zoom.unwrap_or(saved.zoom);
            saved.z = level.unwrap_or(saved.z);
            return false;
        }
        let before = (cfg.display_scale, cfg.z_order);
        cfg.display_scale = zoom.unwrap_or(before.0);
        cfg.z_order = level.unwrap_or(before.1);
        before != (cfg.display_scale, cfg.z_order)
    }

    // Editing restores the ordinary frame without forgetting the target.
    pub fn suspend(&mut self, cfg: &mut VivariumConfig) -> Option<(f64, f64)> {
        self.check = None;
        self.display = None;
        self.fit = None;
        let old = self.original.take()?;
        cfg.display_scale = old.zoom;
        cfg.backing_scale = old.backing;
        cfg.z_order = old.z;
        Some(old.origin)
    }

    /// Return a new native origin only when a geometry change needs applying.
    pub fn refresh(
        &mut self,
        cfg: &mut VivariumConfig,
        origin: (f64, f64),
        displays: impl FnOnce() -> Vec<Display>,
    ) -> Option<(f64, f64)> {
        let Some(id) = self.selected.as_deref() else {
            return self.suspend(cfg);
        };
        let now = Instant::now();
        let mut changed = false;
        if self.check.is_none_or(|due| now >= due) {
            self.check = Some(now + Duration::from_secs(1));
            let screens = displays();
            if screens.is_empty() {
                return None;
            }
            let Some(screen) = screens.into_iter().find(|s| s.id == id) else {
                self.select(None);
                return self.suspend(cfg).or(Some(origin));
            };
            changed = self.display.as_ref() != Some(&screen);
            self.display = Some(screen);
        }
        let screen = self.display.as_ref()?;
        if !changed
            && self
                .fit
                .is_some_and(|f| f.logical == (cfg.logical_w, cfg.logical_h))
        {
            return None;
        }
        let fit = screen.fit(cfg);
        self.original.get_or_insert(Window {
            origin,
            zoom: cfg.display_scale,
            backing: cfg.backing_scale,
            z: cfg.z_order,
        });
        cfg.display_scale = fit.scale / screen.dpi;
        cfg.backing_scale = screen.dpi;
        cfg.z_order = ZOrder::Desktop;
        self.fit = Some(fit);
        Some(screen.origin)
    }
}

pub fn title(ja: bool) -> &'static str {
    if ja {
        "壁紙モード"
    } else {
        "Wallpaper Mode"
    }
}

pub fn off(ja: bool) -> &'static str {
    if ja { "オフ" } else { "Off" }
}
#[cfg(test)]
mod tests;
