//! Animation trigger system — `behavior.toml` data model, 4-layer merge loader,
//! and runtime `BehaviorEngine`.
//!
//! Layer order (later layers append entries; same as `speech.toml`):
//! 1. Builtin common  (`assets/common/behavior.toml`,          embedded via `include_bytes!`)
//! 2. Builtin char    (`assets/{char}/behavior.toml`,          embedded via `include_bytes!`)
//! 3. User char       (`{AppSupport}/{char}/behavior.toml`,    optional file)
//! 4. User common     (`{AppSupport}/common/behavior.toml`,    optional file)

use crate::behavior::State;
use crate::vivarium::personality::{Effects, Traits};

// ---- Embedded builtin data ----

const BUILTIN_COMMON: &[u8] = include_bytes!("../assets/common/behavior.toml");
const BUILTIN_BD:     &[u8] = include_bytes!("../assets/bearded_dragon/behavior.toml");
const BUILTIN_PT:     &[u8] = include_bytes!("../assets/pond_turtle/behavior.toml");
const BUILTIN_LG:     &[u8] = include_bytes!("../assets/leopard_gecko/behavior.toml");

// ---- Data model ----

fn default_weight()       -> f64 { 1.0   }
fn default_interval_min() -> f64 { 60.0  }
fn default_interval_max() -> f64 { 300.0 }

/// A single animation trigger entry from `behavior.toml`.
#[derive(serde::Deserialize, Clone, Debug)]
pub struct BehaviorEntry {
    pub animation: String,
    pub trigger:   crate::speech::TriggerKind,

    // --- random ---
    #[serde(default = "default_weight")]
    pub weight: f64,
    #[serde(default = "default_interval_min")]
    pub interval_min: f64,
    #[serde(default = "default_interval_max")]
    pub interval_max: f64,

    /// If set, only fire when the current state name matches one of these strings.
    pub states: Option<Vec<String>>,

    // --- time (AND conditions) ---
    pub hours:    Option<Vec<u8>>,
    pub weekdays: Option<Vec<String>>,
    pub months:   Option<Vec<u8>>,
    pub seasons:  Option<Vec<String>>,

    // --- weather ---
    pub weather:  Option<Vec<String>>,
    pub temp_max: Option<f64>,
    pub temp_min: Option<f64>,

    // --- state trigger ---
    #[allow(dead_code)]
    pub state: Option<String>,
}

/// Which user interaction fires a `[[reaction]]` entry.
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReactionTrigger {
    Grabbed,
    Dropped,
    Hovered,
}

/// A single reaction entry from `behavior.toml`.
#[derive(serde::Deserialize, Clone, Debug)]
pub struct ReactionEntry {
    pub trigger:   ReactionTrigger,
    pub animation: String,
}

/// Merged behavior data for one character, ready for the trigger engine.
pub struct BehaviorData {
    pub entries:     Vec<BehaviorEntry>,
    pub reactions:   Vec<ReactionEntry>,
    /// Personality from the last `[personality]` section found across all layers.
    pub personality: crate::config::PersonalityConfig,
    vivarium: Traits,
}

// ---- Internal TOML file structure ----

#[derive(serde::Deserialize, Default)]
struct BehaviorFile {
    #[serde(default, rename = "behavior")]
    entries: Vec<BehaviorEntry>,
    #[serde(default, rename = "reaction")]
    reactions: Vec<ReactionEntry>,
    /// Optional `[personality]` section; last non-None layer wins.
    personality: Option<crate::config::PersonalityConfig>,
    vivarium_personality: Option<toml::Value>,
}

// ---- Parsing helpers ----

fn parse_bytes(bytes: &[u8]) -> Option<BehaviorFile> {
    let text = std::str::from_utf8(bytes).ok()?;
    toml::from_str(text).ok()
}

fn parse_path(path: &std::path::Path) -> Option<BehaviorFile> {
    let text = std::fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

// ---- Public API ----

/// Load and merge all 4 layers for `char_name` (e.g. `"bearded_dragon"`).
///
/// Always returns a valid `BehaviorData`; missing or malformed files are silently skipped.
pub fn load(char_name: &str) -> BehaviorData {
    load_layers(char_name, crate::user_config::app_support_dir().as_deref(), None)
}

#[cfg(test)]
pub(crate) fn builtins(species: &str) -> BehaviorData {
    load_layers(species, None, None)
}

fn load_layers(
    char_name: &str,
    app_dir: Option<&std::path::Path>,
    watched: Option<&BehaviorFile>,
) -> BehaviorData {
    let builtin_char: &[u8] = match char_name {
        "bearded_dragon" => BUILTIN_BD,
        "pond_turtle"    => BUILTIN_PT,
        "leopard_gecko"  => BUILTIN_LG,
        _                => b"",
    };

    let mut entries:     Vec<BehaviorEntry>  = Vec::new();
    let mut reactions:   Vec<ReactionEntry>  = Vec::new();
    let mut personality: crate::config::PersonalityConfig = Default::default();

    let mut vivarium = Traits::reference(char_name);
    for bytes in [BUILTIN_COMMON, builtin_char] {
        if let Some(file) = parse_bytes(bytes) {
            vivarium.overlay(file.vivarium_personality.as_ref());
            entries.extend(file.entries);
            reactions.extend(file.reactions);
            if let Some(p) = file.personality { personality = p; }
        }
    }

    // A watched asset replaces species defaults, never the user's higher-priority fields.
    if let Some(file) = watched {
        vivarium.overlay(file.vivarium_personality.as_ref());
    }
    if let Some(app_dir) = app_dir {
        let user_char   = app_dir.join(char_name).join("behavior.toml");
        let user_common = app_dir.join("common").join("behavior.toml");
        for path in [user_char.as_path(), user_common.as_path()] {
            if let Some(file) = parse_path(path) {
                vivarium.overlay(file.vivarium_personality.as_ref());
                entries.extend(file.entries);
                reactions.extend(file.reactions);
                if let Some(p) = file.personality { personality = p; }
            }
        }
    }

    BehaviorData { entries, reactions, personality, vivarium }
}

// ---- Trigger evaluation helpers ----

fn current_time_info() -> (u8, String, u8, String) {
    use chrono::{Datelike, Timelike, Local, Weekday};
    let now = Local::now();
    let hour = now.hour() as u8;
    let weekday = match now.weekday() {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
    .to_owned();
    let month = now.month() as u8;
    let season = match month {
        3..=5  => "spring",
        6..=8  => "summer",
        9..=11 => "autumn",
        _      => "winter",
    }
    .to_owned();
    (hour, weekday, month, season)
}

fn time_matches(e: &BehaviorEntry, hour: u8, weekday: &str, month: u8, season: &str) -> bool {
    if let Some(hs) = &e.hours    { if !hs.contains(&hour)                      { return false; } }
    if let Some(ds) = &e.weekdays { if !ds.iter().any(|d| d == weekday)         { return false; } }
    if let Some(ms) = &e.months   { if !ms.contains(&month)                     { return false; } }
    if let Some(ss) = &e.seasons  { if !ss.iter().any(|s| s == season)          { return false; } }
    true
}

fn weather_matches(e: &BehaviorEntry, info: &crate::weather::WeatherInfo) -> bool {
    if let Some(cats) = &e.weather {
        let cat_str = info.category.as_str();
        if !cats.iter().any(|c| c == cat_str) { return false; }
    }
    if let Some(max) = e.temp_max { if info.temp_c > max { return false; } }
    if let Some(min) = e.temp_min { if info.temp_c < min { return false; } }
    true
}

fn state_name(state: &State) -> &'static str {
    match state {
        State::Falling { .. }              => "Falling",
        State::Airborne { .. }             => "Airborne",
        State::LandingStandUp { .. }       => "LandingStandUp",
        State::Observing { .. }            => "Observing",
        State::Walking { .. }              => "Walking",
        State::Running { .. }              => "Running",
        State::TurningAround { .. }        => "TurningAround",
        State::StandIdle { .. }            => "StandIdle",
        State::SitIdle { .. }              => "SitIdle",
        State::LieIdle { .. }              => "LieIdle",
        State::Sleeping { .. }             => "Sleeping",
        State::SurfaceInteract { .. }      => "SurfaceInteract",
        State::JumpRunup { .. }            => "JumpRunup",
        State::ClimbingUp { .. }           => "ClimbingUp",
        State::ClimbingDown { .. }         => "ClimbingDown",
        State::WallPause { .. }            => "WallPause",
        State::WallEntry { .. }            => "WallEntry",
        State::CornerTransitionSide { .. } => "CornerTransitionSide",
        State::CornerTransitionFront { .. }=> "CornerTransitionFront",
        State::CornerRest { .. }           => "CornerRest",
        State::OneShot { .. }              => "OneShot",
        State::Grabbed                     => "Grabbed",
    }
}

// ---- Engine ----

use std::time::Instant;
use rand::{Rng, SeedableRng, rngs::SmallRng};
use crate::speech::TriggerKind;

/// Per-character animation trigger engine.
///
/// Call [`BehaviorEngine::tick`] every game tick. When it returns `Some`, play the
/// named animation as `State::OneShot`.
///
/// Entries whose `animation` does not exist in the manifest are removed at
/// construction time (silently ignored, per spec).
pub struct BehaviorEngine {
    data:     BehaviorData,
    rng:      SmallRng,
    last_tick: Instant,
    /// Per-entry elapsed time (seconds) since last firing.
    elapsed:  Vec<f64>,
    /// Post-fire cooldown: prevents two animations from firing in rapid succession.
    cooldown: f64,
    // The engine stays with the pet across cage, wallpaper and desktop transitions.
    individual: Traits,
    vivarium_effects: Effects,
    /// Path watched for personality hot-reload (typically `{char_dir}/behavior.toml`).
    personality_path: Option<std::path::PathBuf>,
    /// mtime of `personality_path` at last successful read.
    personality_mtime: Option<std::time::SystemTime>,
}

impl BehaviorEngine {
    pub fn for_pet(
        pet: &crate::user_config::Spawn,
        data: BehaviorData,
        animations: &std::collections::HashMap<String, crate::manifest::AnimationDef>,
    ) -> Self {
        Self::new(pet.species, data, animations, pet.individual)
    }

    /// Create a new engine for `data`, filtered to animations present in `animations`.
    pub fn new(
        species: &str,
        data: BehaviorData,
        animations: &std::collections::HashMap<String, crate::manifest::AnimationDef>,
        individual: Traits,
    ) -> Self {
        let vivarium_effects = data.vivarium.effects(species, individual);
        let entries: Vec<BehaviorEntry> = data.entries.into_iter()
            .filter(|e| animations.contains_key(&e.animation))
            .collect();
        let reactions: Vec<ReactionEntry> = data.reactions.into_iter()
            .filter(|r| animations.contains_key(&r.animation))
            .collect();
        let filtered = BehaviorData { entries, reactions, ..data };

        let mut rng = SmallRng::from_os_rng();
        // Randomize initial elapsed so multiple characters don't sync up.
        let elapsed: Vec<f64> = filtered.entries.iter()
            .map(|e| rng.random::<f64>() * e.interval_max)
            .collect();
        // Small initial cooldown to avoid firing right at startup.
        let cooldown = 10.0 + rng.random::<f64>() * 10.0;

        BehaviorEngine {
            data: filtered,
            rng,
            last_tick: Instant::now(),
            elapsed,
            cooldown,
            individual,
            vivarium_effects,
            personality_path: None,
            personality_mtime: None,
        }
    }

    /// Set the file path to watch for personality hot-reload.
    /// Returns `self` for chaining.
    pub fn with_personality_path(mut self, path: std::path::PathBuf) -> Self {
        self.personality_path = Some(path);
        self
    }

    /// Always derive Free Roam from the unadjusted species settings.
    pub fn personality(&self) -> crate::config::PersonalityConfig {
        let base = &self.data.personality;
        crate::config::PersonalityConfig {
            restlessness: (base.restlessness + self.individual.activity).clamp(0., 1.),
            curiosity: (base.curiosity + self.individual.curiosity).clamp(0., 1.),
            agility: (base.agility + self.individual.agility).clamp(0., 1.),
            sleepiness: base.sleepiness,
        }
    }

    pub(crate) fn set_individual(&mut self, species: &str, traits: Traits) -> bool {
        if self.individual == traits {
            return false;
        }
        self.individual = traits;
        self.vivarium_effects = self.data.vivarium.effects(species, traits);
        true
    }

    pub fn vivarium_effects(&self) -> Effects {
        self.vivarium_effects
    }

    /// Re-read personality from `personality_path` if the file has changed.
    /// Returns `true` when the caller needs to refresh the Free Roam config.
    pub fn reload_personality_if_changed(&mut self, species: &str) -> bool {
        let Some(path) = self.personality_path.clone() else { return false; };
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime == self.personality_mtime { return false; }
        self.personality_mtime = mtime;
        let file = parse_path(&path);
        if mtime.is_some() && file.is_none() {
            return false;
        }
        self.refresh_personality(species, crate::user_config::app_support_dir().as_deref(), file)
    }

    fn refresh_personality(
        &mut self,
        species: &str,
        app_dir: Option<&std::path::Path>,
        file: Option<BehaviorFile>,
    ) -> bool {
        let layers = load_layers(species, app_dir, file.as_ref());
        self.data.vivarium = layers.vivarium;
        self.vivarium_effects = self.data.vivarium.effects(species, self.individual);
        if let Some(p) = file.and_then(|f| f.personality) {
            self.data.personality = p;
            return true;
        }
        false
    }

    /// Called every tick. Returns an animation name to play as `State::OneShot`, or `None`.
    ///
    /// Suppressed when:
    /// - `has_bubble` — a speech bubble is visible
    /// - state is `Falling`, `Airborne`, `Grabbed`, or an unfinished `OneShot`
    pub fn tick(
        &mut self,
        state:   &crate::behavior::State,
        has_bubble: bool,
        weather: Option<&crate::weather::WeatherInfo>,
    ) -> Option<String> {
        let now = Instant::now();
        let dt  = now.duration_since(self.last_tick).as_secs_f64().min(0.5);
        self.last_tick = now;

        for e in &mut self.elapsed { *e += dt; }
        self.cooldown = (self.cooldown - dt).max(0.0);

        // Suppression checks.
        if has_bubble || self.cooldown > 0.0 { return None; }
        if matches!(
            state,
            crate::behavior::State::Falling  { .. }
            | crate::behavior::State::Airborne { .. }
            | crate::behavior::State::Grabbed
            | crate::behavior::State::OneShot { done: false, .. }
        ) {
            return None;
        }

        let sname = state_name(state);
        let (hour, weekday, month, season) = current_time_info();

        // Collect candidates with weights.
        let candidates: Vec<(usize, f64)> = self.data.entries.iter().enumerate()
            .filter_map(|(i, e)| {
                if self.elapsed[i] < e.interval_min { return None; }
                // State filter (optional allow-list).
                if let Some(states) = &e.states {
                    if !states.iter().any(|s| s == sname) { return None; }
                }
                match e.trigger {
                    TriggerKind::Random => Some((i, e.weight)),
                    TriggerKind::Time => {
                        if time_matches(e, hour, &weekday, month, &season) {
                            Some((i, e.weight))
                        } else {
                            None
                        }
                    }
                    TriggerKind::Weather => {
                        weather.and_then(|w| {
                            if weather_matches(e, w) { Some((i, e.weight)) } else { None }
                        })
                    }
                    // State-trigger behaviours are not evaluated here.
                    TriggerKind::State => None,
                }
            })
            .collect();

        if candidates.is_empty() { return None; }

        // Weighted random selection.
        let total: f64 = candidates.iter().map(|(_, w)| *w).sum();
        let pick  = self.rng.random::<f64>() * total;
        let mut acc = 0.0;
        let mut chosen_idx = candidates.last().map(|&(i, _)| i);
        for &(i, w) in &candidates {
            acc += w;
            if pick < acc {
                chosen_idx = Some(i);
                break;
            }
        }

        if let Some(i) = chosen_idx {
            let anim = self.data.entries[i].animation.clone();
            self.elapsed[i] = 0.0;
            self.cooldown   = 5.0 + self.rng.random::<f64>() * 10.0;
            Some(anim)
        } else {
            None
        }
    }

    /// Play the configured drop reaction before entering the surface's landing state.
    pub fn state_after_drop(&self, landing: State) -> State {
        let reaction = self.data.reactions.iter().find(|r| r.trigger == ReactionTrigger::Dropped);
        let Some(reaction) = reaction else {
            return landing;
        };
        State::OneShot {
            animation: reaction.animation.clone(),
            frame: 0,
            frame_elapsed: 0.0,
            done: false,
            return_to: Box::new(landing),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::{
        BehaviorContext, BehaviorScript, Dir, Side, Surface, SurfaceEdge, Transition,
    };
    use crate::config::Config;
    use crate::engine::advance_anim;
    use crate::manifest::AnimationDef;
    use crate::terrestrial_behavior::TerrestrialBehavior;
    use std::collections::HashMap;

    #[test]
    fn vivarium_fields_merge_individually_and_preserve_free_roam() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let species = "leopard_gecko";
        std::fs::create_dir_all(root.join(species)).unwrap();
        std::fs::create_dir_all(root.join("common")).unwrap();
        std::fs::write(
            root.join(species).join("behavior.toml"),
            "[personality]\ncuriosity=0.42\n[vivarium_personality]\nactivity=0.55\ncuriosity=0.4\n",
        ).unwrap();
        std::fs::write(
            root.join("common/behavior.toml"),
            "[vivarium_personality]\nactivity=0.75\ncuriosity='invalid'\nagility=inf\nboldness=1",
        ).unwrap();
        let watched = parse_bytes(b"[vivarium_personality]\nagility=0.69\nactivity=0.2").unwrap();
        let data = load_layers(species, Some(&root), Some(&watched));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(data.vivarium, Traits {
            activity: 0.75, curiosity: 0.4, boldness: 1.0, agility: 0.69,
        });
        let engine = BehaviorEngine::new(species, data, &HashMap::new(), Traits::default());
        assert_eq!(engine.personality().curiosity, 0.42);
        let effects = engine.vivarium_effects();
        assert!((effects.rest() - 0.95).abs() < 1e-12);
        assert_eq!(effects.curiosity, -0.2);
        assert_eq!(effects.exposed(), 1.1);
        assert!((effects.pace() - 1.036).abs() < 1e-12);
    }

    #[test]
    fn free_roam_uses_three_axes_and_keeps_species_sleepiness() {
        for (species, restlessness, curiosity, agility, sleepiness) in [
            ("bearded_dragon", 0.60, 0.50, 0.65, 0.25),
            ("pond_turtle", 0.15, 0.25, 0.35, 0.65),
            ("leopard_gecko", 0.70, 0.75, 0.60, 0.30),
        ] {
            for offset in [Traits::default(), Traits { boldness: 0.2, ..Default::default() },
                Traits { activity: -0.2, curiosity: 0.12, boldness: -0.1, agility: -0.07 }] {
                let engine = BehaviorEngine::new(species, builtins(species), &HashMap::new(), offset);
                let mut cfg = Config::default();
                crate::config::apply_personality(&mut cfg, &engine.personality());
                let r = (restlessness + offset.activity).clamp(0., 1.);
                let c = curiosity + offset.curiosity;
                let a = agility + offset.agility;
                assert!((cfg.corner.corner_jump_prob - (0.04 + 0.32 * r)).abs() < 1e-12);
                assert!((cfg.floor.peek_prob - (0.05 + 0.30 * c)).abs() < 1e-12);
                assert!((cfg.floor.walk_speed - (16. + 48. * a)).abs() < 1e-12);
                assert_eq!(engine.personality().sleepiness, sleepiness);
                assert_eq!(cfg.floor.sleep_duration, [20. + 90. * sleepiness, 55. + 275. * sleepiness]);
                assert_eq!(engine.vivarium_effects(), Traits::reference(species).effects(species, offset));
            }
        }
    }

    #[test]
    fn live_traits_are_absolute_and_zero_restores_the_species() {
        for species in ["bearded_dragon", "pond_turtle", "leopard_gecko"] {
            let mut engine = BehaviorEngine::new(species, builtins(species), &HashMap::new(), Traits::default());
            let base = engine.vivarium_effects();
            let speed = engine.personality().agility;
            let change = Traits { agility: -0.16, boldness: 0.1, ..Default::default() };
            assert!(engine.set_individual(species, change));
            assert!(!engine.set_individual(species, change));
            assert!((engine.personality().agility - (speed - 0.16)).abs() < 1e-12);
            assert!(engine.set_individual(species, Traits::default()));
            assert_eq!(engine.vivarium_effects(), base);
            assert_eq!(engine.personality().agility, speed);
        }
    }

    #[test]
    fn reloading_species_settings_never_compounds_individual_offsets() {
        let species = "leopard_gecko";
        let offset = Traits { activity: 0.1, curiosity: -0.1, boldness: 0.08, agility: 0.15 };
        let mut engine = BehaviorEngine::new(species, builtins(species), &HashMap::new(), offset);
        let file = b"[personality]\nrestlessness=0.6\ncuriosity=0.03\nsleepiness=0.27\nagility=0.9\n\
                     [vivarium_personality]\nactivity=0.62\ncuriosity=0.8\nboldness=0.25\nagility=0.5";
        let base = Traits { activity: 0.62, curiosity: 0.8, boldness: 0.25, agility: 0.5 };
        for _ in 0..3 {
            assert!(engine.refresh_personality(species, None, parse_bytes(file)));
            let p = engine.personality();
            assert_eq!((p.restlessness, p.curiosity, p.agility, p.sleepiness), (0.7, 0., 1., 0.27));
            assert_eq!(engine.vivarium_effects(), base.effects(species, offset));
        }
        let partial = parse_bytes(b"[vivarium_personality]\nactivity=0.68");
        assert!(!engine.refresh_personality(species, None, partial));
        let next = Traits { activity: 0.68, ..Traits::reference(species) };
        assert_eq!(engine.vivarium_effects(), next.effects(species, offset));
        assert_eq!(engine.personality().restlessness, 0.7);
    }

    #[test]
    fn legacy_and_malformed_vivarium_sections_leave_triggers_intact() {
        for extra in ["", "vivarium_personality=false", "vivarium_personality={activity=nan, agility=-1}"] {
            let bytes = format!("{extra}\n[[reaction]]\ntrigger='dropped'\nanimation='walk'");
            let file = parse_bytes(bytes.as_bytes()).unwrap();
            let data = load_layers("pond_turtle", None, Some(&file));
            assert_eq!(data.vivarium, Traits::reference("pond_turtle"));
            assert_eq!(file.reactions.len(), 1);
        }
    }

    #[test]
    fn drop_reaction_resumes_the_landing_state_for_each_surface() {
        let behavior = TerrestrialBehavior::new();
        let config = Config::default();
        let animation = AnimationDef {
            frames: 2,
            frame_secs: 0.25,
            ..Default::default()
        };
        let animations = HashMap::from([(String::from("walk"), animation)]);

        for (settings, should_play) in [
            (
                "[[reaction]]\ntrigger = 'dropped'\nanimation = 'walk'",
                true,
            ),
            ("", false),
            (
                "[[reaction]]\ntrigger = 'dropped'\nanimation = 'missing'",
                false,
            ),
            (
                "[[reaction]]\ntrigger = 'grabbed'\nanimation = 'walk'",
                false,
            ),
        ] {
            let data = BehaviorData {
                reactions: parse_bytes(settings.as_bytes()).unwrap().reactions,
                entries: Vec::new(),
                personality: Default::default(),
                vivarium: Traits::default(),
            };
            let engine = BehaviorEngine::new("bearded_dragon", data, &animations, Traits::default());
            for surface in [
                Surface::WindowTop {
                    win_id: 1,
                    x_local: 50.0,
                },
                Surface::WindowWall {
                    win_id: 1,
                    side: Side::Left,
                    y_local: 20.0,
                },
                Surface::Desktop { x: 100.0 },
            ] {
                let ctx = BehaviorContext {
                    state: &State::Grabbed,
                    surface: &surface,
                    config: &config,
                    facing: Dir::Left,
                    elapsed_secs: 0.0,
                    rng01: 0.0,
                    surface_progress: 0.5,
                    at_edge: false,
                    surface_edge_info: SurfaceEdge::None,
                    jump_target: None,
                    attract_target: None,
                };
                let landing = behavior.on_landed(&ctx);
                let mut state = engine.state_after_drop(landing.clone());
                if should_play {
                    assert!(
                        matches!(&state, State::OneShot { animation, frame: 0, done: false, .. }
                        if animation == "walk")
                    );
                    advance_anim(&mut state, 0.25, &config, &animations);
                    assert!(matches!(
                        behavior.next_state(&BehaviorContext {
                            state: &state,
                            ..ctx
                        }),
                        Transition::Stay
                    ));
                    advance_anim(&mut state, 0.25, &config, &animations);
                    let Transition::To(resumed) = behavior.next_state(&BehaviorContext {
                        state: &state,
                        ..ctx
                    }) else {
                        panic!("Expected the landing state after the final reaction frame");
                    };
                    assert_eq!(resumed, landing);
                } else {
                    assert_eq!(state, landing);
                }
            }
        }
    }
}
