//! Saved enclosures have stable identities, independent of the pets and the glass window.
mod window;
pub use window::{LibraryWindow, run};

use super::{
    BackConfig, BackKind, LayoutLoader, VivariumConfig,
    habitat::{Habitat, logical_width},
};
use crate::storage::atomic_write;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
};

pub type Result<T> = io::Result<T>;

#[derive(Clone, Serialize, Deserialize)]
pub struct Cage {
    pub id: u64,
    pub name: String,
    pub habitat: Habitat,
    pub width: u32,
    pub height: u32,
    pub back: BackConfig,
}

pub fn centimeters(px: u32) -> u32 {
    (px * 3 + 16) / 32
}

impl Cage {
    fn path(&self) -> Result<PathBuf> {
        Ok(directory()?.join(format!("{}.toml", self.id)))
    }

    pub fn load(&self, cfg: &mut VivariumConfig) -> Result<LayoutLoader> {
        if !(super::MIN_LOGICAL_W..=super::MAX_LOGICAL_W).contains(&self.width)
            || !(super::MIN_LOGICAL_H..=super::MAX_LOGICAL_H).contains(&self.height)
        {
            return Err(io::Error::other("Invalid saved vivarium dimensions"));
        }
        let layout = LayoutLoader::saved(self.path()?, self.habitat)?;
        cfg.habitat = self.habitat;
        cfg.logical_w = self.width;
        cfg.logical_h = self.height;
        cfg.back = self.back.clone();
        apply_background(cfg, &layout.current);
        Ok(layout)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Library {
    pub active: u64,
    pub cages: Vec<Cage>,
}

fn directory() -> Result<PathBuf> {
    let root = crate::user_config::app_support_dir()
        .ok_or_else(|| io::Error::other("No application data directory"))?;
    Ok(root.join("vivarium").join("cages"))
}

fn store<T>(edit: impl FnOnce(&mut Library) -> Result<T>, write: bool) -> Result<T> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("library.lock"))?;
    lock.lock()?;
    let index = dir.join("library.json");
    let mut fresh = false;
    let mut library = match fs::read(&index) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fresh = true;
            let cfg = crate::user_config::load();
            let ja = crate::user_config::resolve_display_language(&cfg.display.language) == "ja";
            let mut library = Library {
                active: 1,
                cages: Vec::new(),
            };
            for (i, (habitat, en, jp, w)) in [
                (Habitat::Dry, "Sand and driftwood", "砂地・流木", 90),
                (Habitat::Pond, "Pond and basking bank", "浅瀬・陸場", 120),
                (Habitat::Shelters, "Skulls and cork", "頭骨とコルク", 60),
            ]
            .into_iter()
            .enumerate()
            {
                let id = i as u64 + 1;
                let mut cage = Cage {
                    id,
                    name: if ja { jp } else { en }.into(),
                    habitat,
                    width: logical_width(w),
                    height: logical_width(45),
                    back: Default::default(),
                };
                // Older Windows builds always rendered the 120 cm pond.
                let legacy_habitat = if cfg!(windows) {
                    Habitat::Pond
                } else {
                    cfg.vivarium.habitat
                };
                if habitat == legacy_habitat {
                    cage.width = if cfg!(windows) {
                        logical_width(120)
                    } else {
                        cfg.vivarium.logical_w
                    };
                    cage.height = cfg.vivarium.logical_h;
                    cage.back = cfg.vivarium.back.clone();
                    library.active = id;
                }
                let legacy = dir.parent().unwrap().join(habitat.filename());
                let contents = match fs::read(legacy) {
                    Ok(bytes) => bytes,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        habitat.builtin().as_bytes().to_vec()
                    }
                    Err(e) => return Err(e),
                };
                atomic_write(&cage.path()?, &contents)?;
                library.cages.push(cage);
            }
            library
        }
        Err(e) => return Err(e),
    };
    let value = edit(&mut library)?;
    if fresh || write {
        atomic_write(&index, &serde_json::to_vec_pretty(&library)?)?;
    }
    Ok(value)
}

impl Library {
    pub fn read() -> Result<Self> {
        store(|lib| Ok(lib.clone()), false)
    }
    pub fn cage(&self, id: u64) -> Result<&Cage> {
        self.cages
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| io::Error::other("Vivarium not found"))
    }
    pub fn load_active(cfg: &mut VivariumConfig) -> Result<LayoutLoader> {
        let library = Self::read()?;
        library.cage(library.active)?.load(cfg)
    }
    pub fn activate(id: u64) -> Result<()> {
        store(
            |lib| {
                lib.cage(id)?;
                lib.active = id;
                Ok(())
            },
            true,
        )
    }
    pub fn resize(w: u32, h: u32) -> Result<()> {
        store(
            |lib| {
                let id = lib.active;
                let cage = lib
                    .cages
                    .iter_mut()
                    .find(|c| c.id == id)
                    .ok_or_else(|| io::Error::other("Missing active vivarium"))?;
                cage.width = w;
                cage.height = h;
                Ok(())
            },
            true,
        )
    }
    fn create(
        name: String,
        habitat: Habitat,
        width: u32,
        height: u32,
        copy: Option<u64>,
    ) -> Result<u64> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 80
            || !(30..=180).contains(&width)
            || !(23..=120).contains(&height)
            || (copy.is_none() && habitat == Habitat::Branches && (width < 90 || height < 45))
        {
            return Err(io::Error::other("Invalid vivarium name or dimensions"));
        }
        store(
            |lib| {
                let id = lib.cages.iter().map(|c| c.id).max().unwrap_or(0) + 1;
                let source = copy.map(|id| lib.cage(id)).transpose()?;
                let cage = Cage {
                    id,
                    name: name.into(),
                    habitat: source.map_or(habitat, |c| c.habitat),
                    width: source
                        .filter(|c| centimeters(c.width) == width)
                        .map_or(logical_width(width), |c| c.width),
                    height: source
                        .filter(|c| centimeters(c.height) == height)
                        .map_or(logical_width(height), |c| c.height),
                    back: source.map(|c| c.back.clone()).unwrap_or_default(),
                };
                let bytes = match source {
                    Some(c) => fs::read(c.path()?)?,
                    None => habitat.starter(height).as_bytes().to_vec(),
                };
                atomic_write(&cage.path()?, &bytes)?;
                lib.cages.push(cage);
                Ok(id)
            },
            true,
        )
    }
    fn reorder(&mut self, from: u64, to: u64, width: Option<u32>) -> Result<()> {
        let slots: Vec<_> = self
            .cages
            .iter()
            .enumerate()
            .filter(|(_, cage)| width.is_none_or(|w| centimeters(cage.width) == w))
            .map(|(index, _)| index)
            .collect();
        let position = |id| {
            slots
                .iter()
                .position(|&i| self.cages[i].id == id)
                .ok_or_else(|| io::Error::other("Vivarium ordering has changed"))
        };
        let (from, to) = (position(from)?, position(to)?);
        // Rotate only the matching slots, leaving intervening widths in place.
        if from < to {
            for pair in slots[from..=to].windows(2) {
                self.cages.swap(pair[0], pair[1]);
            }
        } else {
            for pair in slots[to..=from].windows(2).rev() {
                self.cages.swap(pair[0], pair[1]);
            }
        }
        Ok(())
    }
}

fn thumbnail(
    width: u32,
    height: u32,
    back: &BackConfig,
    source: &str,
    parts: &super::PartCatalog,
) -> Result<String> {
    let assembly: super::AssemblyConfig = toml::from_str(source).map_err(io::Error::other)?;
    let mut cfg = VivariumConfig {
        logical_w: width,
        logical_h: height,
        back: back.clone(),
        display_scale: (450. / width as f64).min(190. / height as f64),
        ..Default::default()
    };
    apply_background(&mut cfg, &assembly);
    let frame = super::compose::compose(&cfg, &super::LookConfig::default(), &assembly, parts, &[]);
    png_url(&frame.rgba, frame.w, frame.h)
}

fn png_url(rgba: &[u8], width: u32, height: u32) -> Result<String> {
    use base64::Engine;
    use image::ImageEncoder;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(io::Error::other)?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

pub(crate) fn apply_background(cfg: &mut VivariumConfig, assembly: &super::AssemblyConfig) {
    if let Some(image) = &assembly.background {
        cfg.back.image = image.clone();
        cfg.back.kind = if image.is_empty() {
            BackKind::Gradient
        } else {
            BackKind::Image
        };
        cfg.back.opacity = if image.is_empty() { 0. } else { 1. };
    }
}

pub struct Switch {
    pub config: VivariumConfig,
    pub layout: LayoutLoader,
    pub feet: Vec<(usize, (f64, f64))>,
}

impl Switch {
    pub fn prepare<'a>(
        id: u64,
        window: &VivariumConfig,
        lang: &str,
        residents: impl Iterator<Item = (usize, &'a str, &'a str, f64)>,
    ) -> Result<Self> {
        let mut config = window.clone();
        let mut layout = Library::read()?.cage(id)?.load(&mut config)?;
        let cage = layout.cage(super::inner_rect(config.logical_w, config.logical_h));
        let mut feet = Vec::new();
        for (index, species, name, x) in residents {
            let foot = super::habitat::foothold(&cage, species, x)
                .ok_or_else(|| missing_foot(lang, name))?;
            feet.push((index, foot));
        }
        Library::activate(id)?;
        Ok(Self {
            config,
            layout,
            feet,
        })
    }
}

fn missing_foot(lang: &str, pet: &str) -> io::Error {
    io::Error::other(if lang == "ja" {
        format!("{pet}が乗れる足場がありません。現在のケージを使い続けます。")
    } else {
        format!("There is no usable foothold for {pet}. The current vivarium remains active.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_moves_keep_hidden_slots_and_active_identity() {
        let cages = [90, 45, 90, 120, 90]
            .into_iter()
            .enumerate()
            .map(|(i, width)| Cage {
                id: i as u64,
                name: format!("Cage {i}"),
                habitat: Habitat::Dry,
                width: logical_width(width),
                height: logical_width(45),
                back: Default::default(),
            })
            .collect();
        let mut library = Library { active: 2, cages };
        let ids = |lib: &Library| lib.cages.iter().map(|c| c.id).collect::<Vec<_>>();
        library.reorder(4, 0, Some(90)).unwrap();
        assert_eq!(ids(&library), [4, 1, 0, 3, 2]);
        assert!(library.reorder(4, 1, Some(90)).is_err());
        assert_eq!(ids(&library), [4, 1, 0, 3, 2]);
        library.reorder(4, 2, Some(90)).unwrap();
        assert_eq!(ids(&library), [0, 1, 2, 3, 4]);
        assert_eq!(library.active, 2);
    }
}
