//! Hot-reloadable cage assembly (`assets/vivarium/assembly.toml`) and part catalog.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::occupancy;
use super::{InnerRect, MIN_LOGICAL_H, MIN_LOGICAL_W, WALL_GLASS_W, inner_rect};

pub use occupancy::Occupancy;

const BUILTIN_ASSEMBLY: &str = include_str!("../../assets/vivarium/assembly.toml");
const SOIL_TOML: &str = include_str!("../../assets/vivarium/prop/soil01/part.toml");
const SOIL_PNG: &[u8] = include_bytes!("../../assets/vivarium/prop/soil01/sprite.png");
const WOOD_TOML: &str = include_str!("../../assets/vivarium/prop/wood1/part.toml");
const WOOD_PNG: &[u8] = include_bytes!("../../assets/vivarium/prop/wood1/sprite.png");

/// Only these sprite-rotation angles are cached. Arbitrary degrees are forbidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AngleId {
    Flat,
    Ramp30,
    Rise20,
    Fall20,
    Overturned,
}

impl AngleId {
    pub fn deg(self) -> i16 {
        match self {
            Self::Flat => 0,
            Self::Ramp30 => 30,
            Self::Rise20 => -20,
            Self::Fall20 => 20,
            Self::Overturned => 180,
        }
    }

    /// Clockwise in Y-down cage space (downhill to the right).
    pub fn rad(self) -> f64 {
        (self.deg() as f64).to_radians()
    }
}

/// Snap a walk-segment slope to the two cached sprite angles.
pub fn snap_angle_id(y_left: f64, y_right: f64, w: f64) -> AngleId {
    if w < 1.0 {
        return AngleId::Flat;
    }
    let deg = (y_right - y_left).atan2(w).to_degrees().abs();
    if deg < 15.0 {
        AngleId::Flat
    } else {
        AngleId::Ramp30
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloorKind {
    Flat,
    Ramp,
}

impl FloorKind {
    pub(super) fn from_angle(id: AngleId) -> Self {
        match id {
            AngleId::Flat | AngleId::Overturned => Self::Flat,
            AngleId::Ramp30 | AngleId::Rise20 | AngleId::Fall20 => Self::Ramp,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HAnchor {
    Left,
    Right,
    #[serde(rename = "none")]
    Free,
}

impl Default for HAnchor {
    fn default() -> Self {
        Self::Free
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    Back,
    Front,
}

impl Default for Layer {
    fn default() -> Self {
        Self::Back
    }
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
struct PartToml {
    #[serde(default)]
    entrance_x: Option<f64>,
    #[serde(default = "default_true")]
    solid: bool,
    #[serde(default)]
    name: String,
    #[serde(default = "default_true")]
    allow_back: bool,
    #[serde(default = "default_true")]
    allow_front: bool,
    /// Cage-logical px at instance scale 1.0. 0 = PNG size (1x legacy).
    #[serde(default)]
    dest_w: u32,
    #[serde(default)]
    dest_h: u32,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct Part {
    pub entrance_x: Option<f64>,
    pub solid: bool,
    #[allow(dead_code)]
    pub id: String,
    #[allow(dead_code)]
    pub name: String,
    pub allow_back: bool,
    pub allow_front: bool,
    /// Cage-logical size at instance scale 1.0.
    pub dest_w: u32,
    pub dest_h: u32,
    pub img_w: u32,
    pub img_h: u32,
    pub rgba: Vec<u8>,
}

pub type PartCatalog = HashMap<String, Part>;

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mount {
    #[default]
    Floor,
    Ceiling,
    Wall,
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Instance {
    #[serde(default = "default_watts", skip_serializing_if = "is_default_watts")]
    pub watts: u8,
    /// Full cone angle, independent of the fixture's rotation and the pet's heat target.
    #[serde(default = "default_beam", skip_serializing_if = "is_default_beam")]
    pub beam_deg: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u64>,
    pub part: String,
    #[serde(default)]
    pub mount: Mount,
    #[serde(default)]
    pub min_width_cm: u32,
    #[serde(default)]
    pub center_fraction: Option<f64>,
    #[serde(default)]
    pub flip_x: bool,
    /// Landing center in the original artwork, from the left edge (0..1).
    #[serde(default)]
    pub turtle_landing: Option<f64>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub angle_deg: f64,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub h_anchor: HAnchor,
    #[serde(default)]
    pub layer: Layer,
}

pub const DEFAULT_WATTS: u8 = 50;
pub const MAX_LAMPS: usize = 2;

fn default_watts() -> u8 { DEFAULT_WATTS }
fn is_default_watts(watts: &u8) -> bool { *watts == DEFAULT_WATTS }

pub const BEAM_MIN: u8 = 10;
pub const BEAM_DEFAULT: u8 = 50;
pub const BEAM_MAX: u8 = 90;

fn default_beam() -> u8 { BEAM_DEFAULT }
fn is_default_beam(angle: &u8) -> bool { *angle == BEAM_DEFAULT }

fn default_scale() -> f64 {
    1.0
}

impl Instance {
    fn clamp(&mut self, has_bank: bool) {
        self.watts = if self.part == "basking_lamp" {
            self.watts.min(100)
        } else {
            DEFAULT_WATTS
        };
        self.beam_deg = if self.part == "basking_lamp" {
            self.beam_deg.clamp(BEAM_MIN, BEAM_MAX)
        } else {
            BEAM_DEFAULT
        };
        self.x = self.x.max(0.0);
        // Bank props may be embedded slightly below the bottom of a shallow bed.
        if !has_bank || self.mount != Mount::Floor {
            self.y = self.y.max(0.0);
        }
        self.scale = self.scale.clamp(0.5, 1.5);
        self.angle_deg = self.angle_deg.clamp(-180.0, 180.0);
    }
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct WaterSpec {
    /// Water column height from the inner bottom, in logical px.
    pub depth_px: f64,
    /// Left and right edges as fractions of the inner width. Omitted in legacy layouts.
    #[serde(default)]
    pub span: Option<[f64; 2]>,
    #[serde(default = "default_water_fill")]
    pub fill: String,
    #[serde(default = "default_water_alpha")]
    pub alpha: u8,
}

fn default_water_fill() -> String {
    "#5aa0aa".into()
}
fn default_water_alpha() -> u8 {
    40
}

impl WaterSpec {
    fn bounds(&self, inner: InnerRect) -> std::ops::Range<f64> {
        let [left, right] = self.span.unwrap_or([0.0, 1.0]);
        let x = |f: f64| inner.x as f64 + inner.w as f64 * f.clamp(0.0, 1.0);
        x(left)..x(right)
    }

    fn clamp(&mut self) {
        self.depth_px = self.depth_px.clamp(0.0, 4000.0);
    }
}

/// A cross-section of the substrate, measured from pool bottom to dry crest.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct BankSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sand_ramp: Option<super::shore::SandRamp>,
    #[serde(default)]
    pub pool_on_right: bool,
    pub start_fraction: f64,
    pub crest_fraction: f64,
    pub rise_px: u32,
    #[serde(default)]
    pub sand_px: Option<u32>,
}

impl BankSpec {
    pub fn from_pool_side(&self, fraction: f64) -> f64 {
        if self.pool_on_right { 1.0 - fraction } else { fraction }
    }

    pub(super) fn shade(rgb: &mut [u8], depth: f64, height: f64) {
        let shade = 1.0 - 0.22 * depth.min(height) / height;
        for color in rgb {
            *color = (*color as f64 * shade) as u8;
        }
    }

    fn bake(&self, inner: InnerRect, sand: &Part, ramp: Option<&Part>) -> std::rc::Rc<(Part, Pose)> {
        let thickness = self.sand_px.unwrap_or(sand.dest_h).clamp(1, inner.h.max(1));
        let rise = self.max_rise().min(inner.h.saturating_sub(thickness));
        let h = thickness + rise;
        let w = inner.w;
        let density = 2;
        let (iw, ih) = (w * density, h * density);
        let mut pixels = vec![0; (iw * ih * 4) as usize];
        let ramp = self.sand_ramp.as_ref().zip(ramp);
        for x in 0..iw {
            let local = (x as f64 + 0.5) / density as f64;
            let height = self.height_at(local, w as f64).min(rise as f64);
            let stone = ramp.and_then(|(shore, art)| {
                let px = self.from_pool_side(local / w as f64) * w as f64;
                shore.stone_column(px, art).map(|column| (column, art))
            });
            let first = ((rise as f64 - height) * density as f64).round() as u32;
            for y in first..ih {
                let depth = y - first;
                let sy = depth * sand.img_h / (sand.dest_h * density);
                // Keep the original top edge. Underneath, tile a band of opaque grains
                // and offset each course so the sand does not stretch into stripes.
                let band = (sand.img_h / 3).max(1);
                let (sample_y, shift) = if sy < sand.img_h / 2 {
                    (sy, 0)
                } else {
                    (
                        sand.img_h / 2 + (sy - sand.img_h / 2) % band,
                        (sy / band) * 79,
                    )
                };
                let sample_x = (x * sand.img_w / (sand.dest_w * density) + shift) % sand.img_w;
                let src = ((sample_y * sand.img_w + sample_x) * 4) as usize;
                let dst = ((y * iw + x) * 4) as usize;
                pixels[dst..dst + 4].copy_from_slice(&sand.rgba[src..src + 4]);
                if let Some((column, art)) = &stone {
                    column.blend(art, depth as f64 / density as f64, &mut pixels[dst..dst + 4]);
                }
                Self::shade(&mut pixels[dst..dst + 3], depth as f64, ih as f64);
            }
        }
        let part = Part {
            entrance_x: None,
            id: sand.id.clone(),
            name: sand.name.clone(),
            solid: true,
            allow_back: true,
            allow_front: false,
            dest_w: w,
            dest_h: h,
            img_w: iw,
            img_h: ih,
            rgba: pixels,
        };
        let pose = Pose {
            left: inner.x as f64,
            top: (inner.y + inner.h) as f64 - h as f64,
            sw: w as f64,
            sh: h as f64,
            scale: 1.0,
            angle_deg: 0.0,
            flip_x: false,
        };
        std::rc::Rc::new((part, pose))
    }
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct AssemblyConfig {
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub bank: Option<BankSpec>,
    #[serde(default)]
    pub substrate: Option<String>,
    #[serde(default)]
    pub basking_offset: Option<f64>,
    pub water: WaterSpec,
    #[serde(default)]
    pub instances: Vec<Instance>,
}

impl Default for AssemblyConfig {
    fn default() -> Self {
        parse_assembly(BUILTIN_ASSEMBLY).unwrap_or_else(hardcoded_assembly)
    }
}

fn hardcoded_assembly() -> AssemblyConfig {
    AssemblyConfig {
        background: None,
        substrate: None,
        bank: None,
        basking_offset: None,
        water: WaterSpec {
            span: None,
            depth_px: 80.0,
            fill: default_water_fill(),
            alpha: 60,
        },
        instances: vec![
            Instance {
                watts: DEFAULT_WATTS,
                beam_deg: BEAM_DEFAULT,
                group: None,
                mount: Mount::Floor,
                min_width_cm: 0,
                center_fraction: None,
                turtle_landing: None,
                part: "soil01".into(),
                x: 0.0,
                y: 0.0,
                angle_deg: 0.0,
                flip_x: false,
                scale: 1.0,
                h_anchor: HAnchor::Left,
                layer: Layer::Back,
            },
            Instance {
                watts: DEFAULT_WATTS,
                beam_deg: BEAM_DEFAULT,
                group: None,
                mount: Mount::Floor,
                min_width_cm: 0,
                center_fraction: None,
                turtle_landing: None,
                part: "wood1".into(),
                x: 0.0,
                y: 0.0,
                angle_deg: 0.0,
                flip_x: false,
                scale: 1.0,
                h_anchor: HAnchor::Right,
                layer: Layer::Back,
            },
        ],
    }
}

impl AssemblyConfig {
    pub fn water_bounds(&self, inner: InnerRect) -> std::ops::Range<f64> {
        let range = if let Some(shore) = self.bank.as_ref().and_then(|b| b.sand_ramp.as_ref()) {
            let pool = shore.pool(inner.w as f64);
            inner.x as f64 + pool.start..inner.x as f64 + pool.end
        } else {
            self.water.bounds(inner)
        };
        if self.bank.as_ref().is_some_and(|b| b.pool_on_right) {
            let sum = (2 * inner.x + inner.w) as f64;
            sum - range.end..sum - range.start
        } else {
            range
        }
    }

    pub fn clamp(&mut self) {
        self.water.clamp();
        for inst in &mut self.instances {
            inst.clamp(self.bank.is_some());
        }
    }

    /// Smallest logical width that keeps a non-negative gap between left- and
    /// right-anchored parts. If they already overlap at `current_w`, refuse shrink.
    pub fn min_logical_w(&self, parts: &PartCatalog, current_w: u32) -> u32 {
        let inner = inner_rect(current_w.max(1), MIN_LOGICAL_H);
        let mut left_span = 0.0_f64;
        let mut right_span = 0.0_f64;
        for inst in &self.instances {
            if self.bank.as_ref().is_some_and(|b| b.linked(inst))
                || inst.mount != Mount::Floor
                || inst.center_fraction.is_some()
                || current_w < super::habitat::logical_width(inst.min_width_cm)
            {
                continue;
            }
            let Some(part) = parts.get(&inst.part) else {
                continue;
            };
            let sw = part.dest_w as f64 * inst.scale;
            match inst.h_anchor {
                HAnchor::Left => left_span = left_span.max(inst.x + sw),
                HAnchor::Right => right_span = right_span.max(inst.x + sw),
                HAnchor::Free => {}
            }
        }
        let shore_width = self.bank.as_ref().and_then(|b| b.sand_ramp.as_ref())
            .map_or(0., |s| s.required_width());
        let needed_inner = (left_span + right_span).max(shore_width);
        let walls = (WALL_GLASS_W * 2) as f64;
        if (inner.w as f64) + 0.5 < needed_inner {
            return current_w.max(MIN_LOGICAL_W);
        }
        let needed = (needed_inner + walls - 1e-6).ceil() as u32;
        needed.max(MIN_LOGICAL_W)
    }
}

/// Compatibility alias used by the rest of the crate.
pub type LayoutConfig = AssemblyConfig;

fn parse_assembly(text: &str) -> Option<AssemblyConfig> {
    let mut cfg: AssemblyConfig = toml::from_str(text).ok()?;
    if cfg.bank.as_ref().and_then(|b| b.sand_ramp.as_ref()).is_some_and(|s| !s.valid()) {
        return None;
    }
    cfg.clamp();
    Some(cfg)
}

fn decode_rgba(png: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((w, h, img.into_raw()))
}

fn parse_part(id: &str, toml_text: &str, png: &[u8]) -> Option<Part> {
    let spec: PartToml = toml::from_str(toml_text).ok()?;
    let (img_w, img_h, rgba) = decode_rgba(png)?;
    let dest_w = if spec.dest_w > 0 { spec.dest_w } else { img_w };
    let dest_h = if spec.dest_h > 0 { spec.dest_h } else { img_h };
    Some(Part {
        entrance_x: spec.entrance_x.filter(|v| (0.0..=1.0).contains(v)),
        solid: spec.solid,
        id: id.to_string(),
        name: if spec.name.is_empty() {
            id.to_string()
        } else {
            spec.name
        },
        allow_back: spec.allow_back,
        allow_front: spec.allow_front,
        dest_w,
        dest_h,
        img_w,
        img_h,
        rgba,
    })
}

fn load_part_from_dir(dir: &Path, id: &str) -> Option<Part> {
    let toml_text = std::fs::read_to_string(dir.join("part.toml")).ok()?;
    match std::fs::read(dir.join("sprite.png")) {
        Ok(png) => parse_part(id, &toml_text, &png),
        // The macOS bundle ships these sprites in the executable alongside their fallback specs.
        #[cfg(target_os = "macos")]
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let png = match id {
                "soil01" => SOIL_PNG,
                "wood1" => WOOD_PNG,
                _ => return None,
            };
            parse_part(id, &toml_text, png)
        }
        Err(_) => None,
    }
}

pub fn load_part_catalog() -> PartCatalog {
    load_parts(|_| true)
}

pub(super) fn load_parts(include: impl Fn(&str) -> bool) -> PartCatalog {
    // Opt-in copies keep the original solid props and old layouts unchanged.
    let variants = super::trails::PARTS;
    let mut parts = read_parts(|id| include(id) || variants.iter()
        .any(|(key, source, _)| *source == id && include(key)));
    for &(id, source, name) in variants {
        if include(id) && let Some(mut p) = parts.get(source).cloned() {
            p.id = id.into();
            p.name = name.into();
            // Leave bark above the junction for the wall pose's raised claws.
            if id == "climbing_trunk" { p.dest_w *= 2; }
            p.solid = false;
            parts.insert(id.into(), p);
        }
    }
    parts.retain(|key, _| include(key));
    parts
}

fn read_parts(include: impl Fn(&str) -> bool) -> PartCatalog {
    let mut parts = PartCatalog::new();
    if include("soil01") && let Some(p) = parse_part("soil01", SOIL_TOML, SOIL_PNG) {
        parts.insert("soil01".into(), p);
    }
    if include("wood1") && let Some(p) = parse_part("wood1", WOOD_TOML, WOOD_PNG) {
        parts.insert("wood1".into(), p);
    }
    let root = prop_root();
    #[cfg(windows)]
    if !root.is_dir() {
        for &(id, spec, png) in crate::windows_assets::embedded::VIVARIUM_PARTS {
            if include(id) && let Some(part) = parse_part(id, spec, png) {
                parts.insert(id.into(), part);
            }
        }
        return parts;
    }
    if let Ok(entries) = std::fs::read_dir(&root) {
        for ent in entries.flatten() {
            let path = ent.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if include(id) && let Some(p) = load_part_from_dir(&path, id) {
                parts.insert(id.to_string(), p);
            }
        }
    }
    parts
}

#[derive(Debug, Clone, Copy)]
pub struct Pose {
    pub flip_x: bool,
    pub left: f64,
    pub top: f64,
    pub sw: f64,
    pub sh: f64,
    pub angle_deg: f64,
    pub scale: f64,
}

impl Pose {
    pub fn part_to_cage(self, px: f64, py: f64) -> (f64, f64) {
        let sx = px * self.scale;
        let sx = if self.flip_x { self.sw - sx } else { sx };
        let sy = py * self.scale;
        let ang = self.angle_deg.to_radians();
        let (c, s) = (ang.cos(), ang.sin());
        let dx = sx - self.sw / 2.0;
        let dy = sy - self.sh;
        let rx = dx * c - dy * s;
        let ry = dx * s + dy * c;
        (self.left + self.sw / 2.0 + rx, self.top + self.sh + ry)
    }

    pub fn cage_to_part(self, cx: f64, cy: f64) -> (f64, f64) {
        let ang = self.angle_deg.to_radians();
        let (c, s) = (ang.cos(), ang.sin());
        let rx = cx - (self.left + self.sw / 2.0);
        let ry = cy - (self.top + self.sh);
        let dx = rx * c + ry * s;
        let dy = -rx * s + ry * c;
        let sx = dx + self.sw / 2.0;
        let sx = if self.flip_x { self.sw - sx } else { sx };
        let sy = dy + self.sh;
        let scale = self.scale.max(1e-6);
        (sx / scale, sy / scale)
    }
}

#[derive(Debug, Clone)]
pub struct PlacedInstance {
    pub beam_deg: u8,
    pub entrance_x: Option<f64>,
    pub wall_x: Option<f64>,
    #[allow(dead_code)]
    pub index: usize,
    pub part_id: String,
    pub layer: Layer,
    pub pose: Pose,
}

impl PlacedInstance {
    /// Center of the opening at floor level in the facade artwork.
    pub fn shelter_door(&self) -> Option<(f64, f64)> {
        if self.layer != Layer::Front {
            return None;
        }
        let pose = self.pose;
        Some(pose.part_to_cage(self.entrance_x? * pose.sw / pose.scale, pose.sh / pose.scale))
    }
}

pub fn instance_pose(inner: InnerRect, inst: &Instance, part: &Part) -> Pose {
    let sw = part.dest_w as f64 * inst.scale;
    let sh = part.dest_h as f64 * inst.scale;
    let bottom = inner.y as f64 + inner.h as f64 - inst.y;
    let top = match inst.mount {
        Mount::Floor => bottom - sh,
        Mount::Ceiling | Mount::Wall => inner.y as f64 + inst.y,
    };
    let left = if let Some(fraction) = inst.center_fraction {
        inner.x as f64 + inner.w as f64 * fraction.clamp(0.0, 1.0) - sw * 0.5
    } else {
        match inst.h_anchor {
            HAnchor::Left | HAnchor::Free => inner.x as f64 + inst.x,
            HAnchor::Right => (inner.x + inner.w) as f64 - inst.x - sw,
        }
    };
    Pose {
        left,
        top,
        sw,
        sh,
        angle_deg: inst.angle_deg,
        flip_x: inst.flip_x,
        scale: inst.scale,
    }
}

fn layer_allowed(inst: &Instance, part: &Part) -> bool {
    match inst.layer {
        Layer::Back => part.allow_back,
        Layer::Front => part.allow_front,
    }
}

pub struct LayoutLoader {
    user_override: Option<PathBuf>,
    builtin_path: PathBuf,
    path: PathBuf,
    last_modified: Option<SystemTime>,
    resolved: Option<std::rc::Rc<super::CageLayout>>,
    part_files: Vec<(String, Option<SystemTime>, Option<SystemTime>)>,
    next_check: std::time::Instant,
    pub current: AssemblyConfig,
    pub parts: PartCatalog,
}

impl LayoutLoader {
    pub fn load(habitat: super::habitat::Habitat) -> Self {
        Self::from_path(habitat, Self::user_path(habitat))
    }

    #[cfg(test)]
    pub fn preset(habitat: super::habitat::Habitat) -> Self {
        Self::from_path(habitat, None)
    }

    fn from_path(habitat: super::habitat::Habitat, user_override: Option<PathBuf>) -> Self {
        let builtin_path = vivarium_dir().join(habitat.filename());
        let path = user_override.as_ref().filter(|p| p.is_file()).unwrap_or(&builtin_path).clone();
        let current = std::fs::read_to_string(&path).ok().and_then(|text| parse_assembly(&text))
            .unwrap_or_else(|| parse_assembly(habitat.builtin()).expect("invalid bundled habitat"));
        Self::with_assembly(builtin_path, user_override, path, current)
    }

    pub(super) fn saved(path: PathBuf, habitat: super::habitat::Habitat) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(&path)?;
        let current = parse_assembly(&text)
            .ok_or_else(|| std::io::Error::other("Invalid saved cage layout"))?;
        Ok(Self::with_assembly(
            vivarium_dir().join(habitat.filename()),
            Some(path.clone()),
            path,
            current,
        ))
    }

    fn with_assembly(
        builtin_path: PathBuf,
        user_override: Option<PathBuf>,
        path: PathBuf,
        current: AssemblyConfig,
    ) -> Self {
        Self {
            builtin_path,
            user_override,
            last_modified: modified(&path),
            part_files: part_stamps(&current),
            current,
            path,
            resolved: None,
            next_check: std::time::Instant::now(),
            parts: load_part_catalog(),
        }
    }

    fn user_path(habitat: super::habitat::Habitat) -> Option<PathBuf> {
        Some(
            crate::user_config::app_support_dir()?
                .join("vivarium")
                .join(habitat.filename()),
        )
    }

    pub fn save(
        &mut self,
        draft: &AssemblyConfig,
        cage: std::rc::Rc<super::CageLayout>,
    ) -> std::io::Result<()> {
        let path = self
            .user_override
            .clone()
            .ok_or_else(|| std::io::Error::other("Application Support is unavailable"))?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.try_lock().map_err(std::io::Error::other)?;
        let original = if path == self.path { Some(std::fs::read(&path)?) } else { None };
        if modified(&self.path) != self.last_modified || (path != self.path && path.exists()) {
            return Err(std::io::Error::other(
                "Layout changed on disk. Reopen the editor before saving.",
            ));
        }
        let contents = toml::to_string_pretty(draft).map_err(std::io::Error::other)?;
        if let Some(original) = original {
            crate::storage::replace(&path, &original, contents.as_bytes())?;
        } else {
            crate::storage::create(&path, contents.as_bytes())?;
        }
        self.path = path;
        self.last_modified = modified(&self.path);
        self.current = draft.clone();
        self.part_files = part_stamps(draft);
        self.resolved = Some(cage);
        Ok(())
    }

    pub fn menu_foot(&mut self, cfg: &super::VivariumConfig, species: &str) -> Option<(f64, f64)> {
        let layout = self.cage(super::inner_rect(cfg.logical_w, cfg.logical_h));
        super::startup::foothold(species, cfg, &layout, self.current.bank.as_ref())
    }

    pub fn cage(&mut self, inner: InnerRect) -> std::rc::Rc<super::CageLayout> {
        if let Some(cage) = &self.resolved {
            if cage.inner == inner {
                return std::rc::Rc::clone(cage);
            }
        }
        let cage = std::rc::Rc::new(resolve_layout(inner, &self.current, &self.parts));
        self.resolved = Some(std::rc::Rc::clone(&cage));
        cage
    }

    /// Call each tick. `true` if values changed.
    pub fn reload_if_changed(&mut self) -> bool {
        let now = std::time::Instant::now();
        if now < self.next_check { return false; }
        self.next_check = now + std::time::Duration::from_millis(700);
        let path = self
            .user_override
            .as_ref()
            .filter(|p| p.is_file())
            .unwrap_or(&self.builtin_path);
        let mtime = modified(path);
        let config = if *path != self.path || mtime != self.last_modified {
            let Some(config) = std::fs::read_to_string(path)
                .ok()
                .and_then(|text| parse_assembly(&text))
            else {
                return false;
            };
            self.path = path.clone();
            self.last_modified = mtime;
            config
        } else {
            self.current.clone()
        };
        let stamps = part_stamps(&config);
        let parts_changed = stamps != self.part_files;
        if !parts_changed && self.current == config { return false; }
        if parts_changed {
            self.parts = load_part_catalog();
            self.part_files = stamps;
        }
        if parts_changed || super::edit::walk_changed(&self.current, &config, &self.parts) {
            self.resolved = None;
        } else if self.current.instances != config.instances {
            if let Some(old) = &mut self.resolved {
                let updated = assemble(old.inner, &config, &self.parts, Some(old), old.bank.as_ref());
                *old = std::rc::Rc::new(updated);
            }
        } else if let Some(cage) = &mut self.resolved {
            let cage = std::rc::Rc::make_mut(cage);
            cage.waterline = ((cage.inner.y + cage.inner.h) as f64 - config.water.depth_px).max(cage.inner.y as f64);
            cage.water_bounds = config.water_bounds(cage.inner);
            cage.clip_water_to_ground = config.water.span.is_some() || config.bank.as_ref().is_some_and(|b| b.sand_ramp.is_some());
            cage.water_alpha = config.water.alpha;
            cage.water_fill.clone_from(&config.water.fill);
            cage.lamps = super::thermal::sources(cage.inner, &config, &cage.placed);
            cage.trails = std::rc::Rc::new(super::trails::Network::build(cage));
        }
        self.current = config;
        true
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn part_stamps(config: &AssemblyConfig) -> Vec<(String, Option<SystemTime>, Option<SystemTime>)> {
    let root = prop_root();
    let mut ids: Vec<_> = config.instances.iter().map(|i| &i.part).chain(config.substrate.iter()).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter().filter(|id| crate::manifest::is_safe_asset_name(id)).map(|id| {
        let source = super::trails::PARTS.iter()
            .find(|(alias, _, _)| *alias == id.as_str()).map_or(id.as_str(), |(_, source, _)| *source);
        let dir = root.join(source);
        (id.clone(), modified(&dir.join("part.toml")), modified(&dir.join("sprite.png")))
    }).collect()
}

fn vivarium_dir() -> PathBuf {
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/vivarium");
    if dev.exists() {
        return dev;
    }
    if let Some(exe) = std::env::current_exe().ok() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("../Resources/assets/vivarium").canonicalize().ok();
            if let Some(p) = bundled.filter(|p| p.exists()) {
                return p;
            }
        }
    }
    dev
}

fn prop_root() -> PathBuf {
    vivarium_dir().join("prop")
}

/// Place instances, derive occupancy blobs, and walk skylines.
pub fn resolve_layout(
    inner: InnerRect,
    assembly: &AssemblyConfig,
    parts: &PartCatalog,
) -> super::CageLayout {
    assemble(inner, assembly, parts, None, None)
}

/// During editing, share the committed walk surfaces and only resolve drawing poses.
pub fn assemble(
    inner: InnerRect,
    assembly: &AssemblyConfig,
    parts: &PartCatalog,
    walk: Option<&super::CageLayout>,
    cached_bank: Option<&std::rc::Rc<(Part, Pose)>>,
) -> super::CageLayout {
    let inner_bottom = inner.y as f64 + inner.h as f64;
    let waterline = (inner_bottom - assembly.water.depth_px).max(inner.y as f64);
    let mut placed = Vec::new();
    let mut turtle_landings = Vec::new();
    let substrate = assembly.substrate.as_ref().and_then(|id| parts.get(id));
    let bank = assembly
        .bank
        .as_ref()
        .zip(substrate)
        .map(|(profile, sand)| {
            cached_bank
                .cloned()
                .unwrap_or_else(|| profile.bake(inner, sand, parts.get("shore_ramp")))
        });
    if let Some(part) = substrate.filter(|_| bank.is_none()) {
        let tile_w = part.dest_w.max(1);
        for offset in (0..inner.w).step_by(tile_w as usize) {
            // Overlap the final tile so neither glass side is painted over.
            let left = inner.x + offset.min(inner.w.saturating_sub(tile_w));
            placed.push(PlacedInstance {
                beam_deg: BEAM_DEFAULT,
                entrance_x: None,
                wall_x: None,
                index: placed.len(),
                part_id: part.id.clone(),
                layer: Layer::Back,
                pose: Pose {
                    left: left as f64,
                    top: inner_bottom - part.dest_h as f64,
                    sw: tile_w as f64,
                    sh: part.dest_h as f64,
                    angle_deg: 0.0,
                    flip_x: false,
                    scale: 1.0,
                },
            });
        }
    }
    for (index, inst) in assembly.instances.iter().enumerate() {
        if assembly.bank.as_ref().is_some_and(|b| b.linked(inst))
            || inner.w + 2 * WALL_GLASS_W < super::habitat::logical_width(inst.min_width_cm)
        {
            continue;
        }
        let Some(part) = parts.get(&inst.part) else {
            continue;
        };
        if !layer_allowed(inst, part) {
            continue;
        }
        let pose = instance_pose(inner, inst, part);
        if let Some(fraction) = inst.turtle_landing {
            let (x, _) = pose.part_to_cage(part.dest_w as f64 * fraction.clamp(0.0, 1.0), 0.0);
            turtle_landings.push(x);
        }
        placed.push(PlacedInstance {
            beam_deg: inst.beam_deg,
            entrance_x: part.entrance_x,
            wall_x: (inst.mount == Mount::Wall).then_some(match inst.h_anchor {
                HAnchor::Right => (inner.x + inner.w) as f64,
                _ => inner.x as f64,
            }),
            index,
            part_id: inst.part.clone(),
            layer: inst.layer,
            pose,
        });
    }
    let pool_rest_x = assembly.bank.as_ref().and_then(|profile| {
        if let Some(shore) = &profile.sand_ramp {
            let w = inner.w as f64;
            let (landing, rest) = shore.targets(w);
            let project = |x: f64| inner.x as f64 + w * profile.from_pool_side(x / w);
            turtle_landings.insert(0, project(landing));
            return Some(project(rest));
        }
        let shore = inner.x as f64 + inner.w as f64 * profile.from_pool_side(profile.start_fraction);
        placed.iter().filter(|p| p.part_id == "shore_ramp").find_map(|ramp| {
            let toe = if ramp.pose.flip_x { ramp.pose.left + ramp.pose.sw } else { ramp.pose.left };
            let gap = if profile.pool_on_right { toe - shore } else { shore - toe };
            (ramp.pose.flip_x != profile.pool_on_right && gap > 0.).then_some((toe + shore) * 0.5)
        })
    });
    let (occ, mut floors) = match walk {
        Some(cage) => (cage.occupancy.clone(), cage.floors.clone()),
        None => {
            let occ = occupancy::build_occupancy(inner, &placed, parts, bank.as_deref());
            let floors = occupancy::floors_from_occupancy(&occ);
            (std::rc::Rc::new(occ), floors)
        }
    };
    if floors.is_empty() {
        let y = inner_bottom;
        floors.push(super::Floor {
            id: "basin".into(),
            kind: FloorKind::Flat,
            x: inner.x as f64,
            w: inner.w as f64,
            y_left: y,
            y_right: y,
            vis_h: 8.0,
            fill: String::new(),
            alpha: 0,
            angle_id: AngleId::Flat,
        });
    }
    let mut cage = super::CageLayout {
        trails: Default::default(),
        floors,
        bank,
        turtle_landings,
        pool_rest_x,
        water_bounds: assembly.water_bounds(inner),
        clip_water_to_ground: assembly.water.span.is_some() || assembly.bank.as_ref().is_some_and(|b| b.sand_ramp.is_some()),
        waterline,
        water_fill: assembly.water.fill.clone(),
        water_alpha: assembly.water.alpha,
        inner,
        lamps: super::thermal::sources(inner, assembly, &placed),
        placed,
        occupancy: occ,
        preview_water_floor: None,
    };
    cage.trails = std::rc::Rc::new(super::trails::Network::build(&cage));
    cage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_assembly_toml_parses() {
        let cfg = parse_assembly(BUILTIN_ASSEMBLY).expect("assets/vivarium/assembly.toml");
        assert!(
            cfg.water.alpha <= 80,
            "water should stay almost transparent"
        );
        assert_eq!(cfg.instances.len(), 2);
        assert!(
            cfg.instances
                .iter()
                .any(|i| i.part == "soil01" && i.h_anchor == HAnchor::Left)
        );
        assert!(
            cfg.instances
                .iter()
                .any(|i| i.part == "wood1" && i.h_anchor == HAnchor::Right)
        );
    }

    #[test]
    fn builtin_parts_parse() {
        let parts = load_part_catalog();
        let soil = parts.get("soil01").expect("missing soil01");
        assert_eq!(soil.dest_w, 837);
        assert_eq!(soil.dest_h, 94);
        assert_eq!(soil.img_w, soil.dest_w * 2);
        assert_eq!(soil.img_h, soil.dest_h * 2);
        let wood = parts.get("wood1").expect("missing wood1");
        assert_eq!(wood.dest_w, 669);
        assert_eq!(wood.dest_h, 133);
        assert_eq!(wood.img_w, wood.dest_w * 2);
        assert_eq!(wood.img_h, wood.dest_h * 2);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bundled_part_metadata_uses_embedded_art_until_a_sprite_is_supplied() {
        let dir = std::env::temp_dir().join(format!("pm-bundled-part-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("part.toml"), "dest_w = 123").unwrap();

        let wood = load_part_from_dir(&dir, "wood1").unwrap();
        assert_eq!(wood.dest_w, 123);
        assert_eq!(wood.rgba, decode_rgba(WOOD_PNG).unwrap().2);
        assert!(load_part_from_dir(&dir, "custom").is_none());

        std::fs::write(dir.join("sprite.png"), SOIL_PNG).unwrap();
        let replacement = load_part_from_dir(&dir, "wood1").unwrap();
        assert_eq!(replacement.dest_w, 123);
        assert_eq!(replacement.rgba, decode_rgba(SOIL_PNG).unwrap().2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fixtures_keep_their_mounts_and_leave_the_terrain_clear() {
        use super::super::habitat::{Habitat, logical_width};

        let loader = LayoutLoader::preset(Habitat::Dry);
        let mut unlit = loader.current.clone();
        unlit.instances.retain(|part| part.part != "basking_lamp" && part.part != "uvb_tube");
        for (width, height) in [(45, 320), (60, 400), (90, 480), (120, 640)] {
            let inner = inner_rect(logical_width(width), height);
            let cage = resolve_layout(inner, &loader.current, &loader.parts);
            let floor_only = resolve_layout(inner, &unlit, &loader.parts);
            let lamp = cage.placed.iter().find(|p| p.part_id == "basking_lamp").unwrap();
            let uvb = cage.placed.iter().find(|p| p.part_id == "uvb_tube").unwrap();
            let (x, y) = cage.lamps[0].origin;
            assert_eq!(lamp.pose.top, inner.y as f64);
            assert_eq!(lamp.pose.left + lamp.pose.sw, (inner.x + inner.w) as f64 - 73.0);
            assert_eq!(x, lamp.pose.left + lamp.pose.sw / 2.0);
            assert_eq!(y, lamp.pose.top + lamp.pose.sh);
            assert_eq!(uvb.wall_x, Some(inner.x as f64));
            assert_eq!(uvb.pose.top, inner.y as f64 + 17.0);
            assert!(uvb.pose.left + uvb.pose.sw < lamp.pose.left);
            assert!(floor_only.lamps.is_empty());
            for x in inner.x..inner.x + inner.w {
                assert_eq!(cage.occupancy.skyline_y(x as f64), floor_only.occupancy.skyline_y(x as f64));
            }
        }
    }

    #[test]
    fn reload_reuses_ground_for_water_and_rebuilds_after_removing_a_prop() {
        use super::super::habitat::Habitat;
        use std::rc::Rc;

        let mut loader = LayoutLoader::preset(Habitat::Pond);
        let inner = inner_rect(960, 640);
        let original = loader.cage(inner);
        let at = inner.x as f64 + inner.w as f64 * 0.68;
        let elevated = original.occupancy.skyline_y(at).unwrap();
        let original_address = Rc::as_ptr(&original);
        drop(original);
        let path = std::env::temp_dir().join(format!("petitmates-pond-{}.toml", std::process::id()));
        loader.user_override = Some(path.clone());
        let source = Habitat::Pond.builtin().replace("depth_px = 98", "depth_px = 110");
        let reload = |loader: &mut LayoutLoader, source: &str| {
            std::fs::write(&path, source).unwrap();
            loader.last_modified = None;
            loader.next_check = std::time::Instant::now();
            assert!(loader.reload_if_changed());
        };
        reload(&mut loader, &source);
        let revised_water = loader.cage(inner);
        assert_eq!(Rc::as_ptr(&revised_water), original_address);
        assert_eq!(revised_water.waterline, (inner.y + inner.h) as f64 - 110.0);
        let dim = source.replace("part = \"basking_lamp\"", "part = \"basking_lamp\"\nwatts = 20");
        reload(&mut loader, &dim);
        let revised_light = loader.cage(inner);
        assert_eq!(revised_light.lamps[0].watts, 20);
        assert!(Rc::ptr_eq(&revised_water.occupancy, &revised_light.occupancy));
        reload(&mut loader, source.split("[[instances]]").next().unwrap());
        let sand = loader.cage(inner);
        assert!(!Rc::ptr_eq(&sand, &revised_water));
        assert!(sand.occupancy.skyline_y(at).unwrap() > elevated + 3.0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn editor_saves_once_and_preserves_concurrent_user_edits() {
        use super::super::habitat::Habitat;
        use std::rc::Rc;

        let dir = std::env::temp_dir().join(format!("pm-editor-test-{}", rand::random::<u64>()));
        let path = dir.join("pond.toml");
        let load = || LayoutLoader::from_path(Habitat::Pond, Some(path.clone()));
        let mut loader = load();
        let mut second = load();
        let inner = inner_rect(1280, 416);
        let mut draft = loader.current.clone();
        draft.background = Some("forest_floor".into());
        let cage = loader.cage(inner);
        loader.save(&draft, cage.clone()).unwrap();
        assert!(Rc::ptr_eq(&cage, &loader.cage(inner)));
        assert!(!loader.reload_if_changed());
        assert_eq!(load().current, draft);
        let stale = second.current.clone();
        assert!(second.save(&stale, cage).is_err());
        assert!(second.reload_if_changed());
        assert_eq!(second.current, draft);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn omitted_dest_defaults_to_png_size() {
        let part = parse_part("x", "name = \"x\"\n", SOIL_PNG).unwrap();
        assert_eq!(part.dest_w, part.img_w);
        assert_eq!(part.dest_h, part.img_h);
        let part = parse_part("x", "name = \"x\"\ndest_w = 40\ndest_h = 20\n", SOIL_PNG).unwrap();
        assert_eq!(part.dest_w, 40);
        assert_eq!(part.dest_h, 20);
        assert!(part.img_w > 40);
    }
}
