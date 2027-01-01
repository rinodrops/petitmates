use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::path::Path;

/// Returns `true` if `name` is safe to use as a sprite filename stem.
///
/// Rejects empty names, path separators, parent-directory components,
/// absolute paths, and embedded NUL bytes.  Built-in characters always use
/// safe names, but this guard is the groundwork for loading untrusted
/// `.pmate` manifests where a hostile `[sprites]` key such as
/// `"../../../../etc/passwd"` must never escape the sprite directory.
pub fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('\0')
        && !std::path::Path::new(name).is_absolute()
}

// ── Animation definitions ─────────────────────────────────────────────────────

#[derive(serde::Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum AnimMode {
    Loop,
    PingPong,
    Once,
}

impl Default for AnimMode {
    fn default() -> Self { AnimMode::PingPong }
}

fn default_frame_secs() -> f64 { 0.12 }

#[derive(serde::Deserialize, Debug, Clone, Default)]
pub struct VerticalOscillation {
    pub amplitude: f64,
    pub phase_per_frame: f64,
}

#[derive(serde::Deserialize, Debug, Clone)]
pub struct AnimationDef {
    pub frames: u8,
    /// Source pixels per gait cycle at the canonical 512 px display width.
    #[serde(default)]
    pub stride_px: f64,
    #[serde(default)]
    pub mode: AnimMode,
    /// Seconds per frame (used by OneShot and future animations).
    #[serde(default = "default_frame_secs")]
    pub frame_secs: f64,
    #[serde(default)]
    pub vertical_oscillation: Option<VerticalOscillation>,
}

impl Default for AnimationDef {
    fn default() -> Self { AnimationDef { frames: 3, stride_px: 0., mode: AnimMode::PingPong, frame_secs: 0.12, vertical_oscillation: None } }
}

impl AnimationDef {
    pub fn distance_driven(&self) -> bool {
        self.stride_px.is_finite() && self.stride_px > 0. && self.frames > 0
    }

    /// Total number of ticks in one full animation cycle.
    pub fn cycle_len(&self) -> u8 {
        match self.mode {
            AnimMode::Loop | AnimMode::Once => self.frames.max(1),
            AnimMode::PingPong => {
                if self.frames <= 1 { 1 } else { 2 * (self.frames - 1) }
            }
        }
    }

    /// Convert a tick counter (0..cycle_len) to a sprite index (0..frames).
    pub fn sprite_index(&self, tick: u8) -> u8 {
        match self.mode {
            AnimMode::Loop => tick % self.frames.max(1),
            AnimMode::Once => tick.min(self.frames.saturating_sub(1)),
            AnimMode::PingPong => {
                let n = self.frames;
                if n <= 1 { return 0; }
                let period = 2 * (n - 1);
                let t = tick % period;
                if t < n { t } else { period - t }
            }
        }
    }
}

// ── Sprite attachment types ───────────────────────────────────────────────────

/// Sprite attachment types for anchor-point calculation.
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Attachment {
    /// Attached at a single point (x, y) in sprite coordinates.
    Point,
    /// Attached along the right edge at x; hangs on a vertical surface.
    LineX,
    /// Attached along the bottom edge at y; stands on a horizontal surface.
    LineY,
}

#[derive(serde::Deserialize, Debug, Clone)]
pub struct SpriteInfo {
    pub attachment: Attachment,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(serde::Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SurfaceConfig {
    /// Affinity for water surfaces in [0.0, 1.0].
    /// 0.0 = never enters water; 1.0 = almost always in water.
    /// Controls `PhysicsWorld::Water` transitions and `WindowBottom` access.
    pub water_affinity: f64,
}

impl Default for SurfaceConfig {
    fn default() -> Self { SurfaceConfig { water_affinity: 0.0 } }
}

#[derive(serde::Deserialize, Debug)]
pub struct Manifest {
    /// Pixel width the sprite was authored at (used for scaling).
    pub canonical_width: f64,
    #[serde(default)]
    pub sprites: HashMap<String, SpriteInfo>,
    #[serde(default)]
    pub animations: HashMap<String, AnimationDef>,
    #[serde(default)]
    pub surfaces: SurfaceConfig,
}

impl Manifest {
    /// Opt in only with a complete set of matching poses. Older packs
    /// keep their own walking, wall and pause sequences.
    pub fn has_turtle_motion(&self) -> bool {
        self.animations.get("descend").is_some_and(|a| a.frames == 8 && a.distance_driven())
            && self.animations.get("climb").is_some_and(|a| a.frames == 12 && a.distance_driven())
            && [("wall", 12), ("down", 8), ("base", 5), ("rim", 4)].into_iter().all(|(kind, count)| {
                (0..count).all(|i| self.sprites.contains_key(&format!("s-hang-{kind}-{i}")))
            })
            && ["s-brake-1", "s-brake-2", "s-push", "s-lower", "s-pause",
                "s-ease-1", "s-ease-2", "s-ease-3", "s-ease-4"].iter().all(|id| self.sprites.contains_key(*id))
    }

    pub fn has_dragon_motion(&self) -> bool {
        [("climb", "wall", 12), ("descend", "down", 12)].iter().all(|(key, group, n)| {
            self.animations.get(*key).is_some_and(|a| a.frames == *n && a.distance_driven())
                && (0..*n).all(|i| self.sprites.contains_key(&format!("s-hang-{group}-{i}")))
        }) && self.animations.get("walk").is_some_and(|a| a.frames == 12 && a.distance_driven())
            && (0..12).all(|i| self.sprites.contains_key(&format!("s-walk-{i}")))
            && ["entry", "exit"].iter().all(|group| {
                (0..17).all(|i| self.sprites.contains_key(&format!("s-hang-{group}-{i}")))
            })
            && ["s-brake-1", "s-brake-2", "s-push", "s-lower", "s-pause", "s-settle",
                "s-stand-close", "s-sit", "s-relax-1", "s-relax-2", "s-relax-3",
                "s-hang-plant", "s-hang-hook", "s-hang-pull", "s-hang-clear", "s-hang-sweep",
                "s-hang-corner", "f-hang-corner"].iter().all(|id| self.sprites.contains_key(*id))
    }

    pub fn has_gestures(&self) -> bool {
        (0..3).all(|i| self.sprites.contains_key(&format!("s-gesture-{i}")))
    }

    /// Foot position from the left in the authored, unmirrored side view.
    pub fn feet(&self) -> HashMap<String, f64> {
        self.sprites.iter().filter_map(|(name, info)| {
            if !matches!(info.attachment, Attachment::LineY) { return None; }
            Some((name.clone(), info.x.filter(|x| x.is_finite() && *x > 0.)?))
        }).collect()
    }

    /// Only expose contiguous frames. An incomplete pack may omit the walk entirely.
    pub fn playable_animations(&self) -> HashMap<String, AnimationDef> {
        let mut animations = self.animations.clone();
        let walk = animations.entry("walk".into()).or_default();
        if walk.mode == AnimMode::PingPong {
            walk.frames = walk.frames.min(128);
        }
        walk.frames = (0..walk.frames)
            .find(|i| !self.sprites.contains_key(&format!("s-walk-{i}")))
            .unwrap_or(walk.frames);
        animations
    }

    /// Returns the `AnimationDef` for `name`, falling back to the default
    /// (3 frames, ping-pong) when the animation is not defined in the manifest.
    #[allow(dead_code)]
    pub fn anim(&self, name: &str) -> AnimationDef {
        self.animations.get(name).cloned().unwrap_or_default()
    }
}

/// Parse a `Manifest` from filesystem TOML (used for hot-reload on macOS).
#[cfg(target_os = "macos")]
pub fn load(char_dir: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(char_dir.join("manifest.toml")).ok()?;
    toml::from_str(&text).ok()
}

/// Parse a `Manifest` from raw TOML bytes (used for embedded assets on Windows).
#[cfg(target_os = "windows")]
pub fn load_from_bytes(bytes: &[u8]) -> Option<Manifest> {
    let text = std::str::from_utf8(bytes).ok()?;
    toml::from_str(text).ok()
}
