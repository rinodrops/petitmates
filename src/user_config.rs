/// User-specific settings persisted in `user.toml`.
///
/// Located in the OS-standard application support directory:
/// - macOS:   ~/Library/Application Support/PetitMates/user.toml
/// - Windows: %APPDATA%\PetitMates\user.toml
///
/// The file is auto-generated with defaults on first launch.
/// Users can edit it manually, or via the settings window (**Settings…** in the menu).
/// Saved Settings changes take effect when the settings window closes and most require a restart.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

pub(crate) mod live;
pub(crate) static WRITER: Mutex<()> = Mutex::new(());

/// Environment variable set on a Windows replacement instance while the prior
/// process is shutting down (single-instance mutex handoff).
#[cfg(target_os = "windows")]
pub const RESTART_ENV: &str = "PETITMATES_RESTARTING";

static SETTINGS_WATCHER_ACTIVE: Mutex<bool> = Mutex::new(false);
// The watcher runs off the UI thread. Coalesce saves until the next idle cage frame.
static PENDING_ZOOM: Mutex<Option<f64>> = Mutex::new(None);

pub(crate) fn take_zoom() -> Option<f64> {
    PENDING_ZOOM.lock().unwrap().take()
}

static RESTART_REQUESTED: AtomicBool = AtomicBool::new(false);

/// `true` when this process was spawned to replace a settings-session exit (Windows).
#[cfg(target_os = "windows")]
pub fn is_restarting_instance() -> bool {
    std::env::var_os(RESTART_ENV).is_some()
}

/// Main loop should relaunch and exit (settings window closed). Consumed once per request.
pub fn take_restart_request() -> bool {
    RESTART_REQUESTED.swap(false, Ordering::SeqCst)
}

// ---- Config structs ----

/// Settings may write slider/drag values as TOML floats (e.g. `300.0`); accept integers too.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum TomlU32 {
    Int(i64),
    Float(f64),
}

fn deserialize_u32_lossy<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match TomlU32::deserialize(deserializer)? {
        TomlU32::Int(v) if u32::try_from(v).is_ok() => Ok(v as u32),
        TomlU32::Float(v) if v >= 0.0 => Ok(v.round() as u32),
        _ => Err(serde::de::Error::custom("expected non-negative number")),
    }
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone)]
#[serde(default)]
pub struct DisplayConfig {
    /// Character sprite size in pixels (applies to all characters).
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub sprite_size: u32,
    /// Font size in points for speech bubbles (OS default font).
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub font_size: u32,
    /// Speech bubble display language: `"os"`, `"en"`, or `"ja"`.
    /// When absent or `"os"`, the OS preferred language is used (falls back to `"en"`).
    pub language: Option<String>,
    /// Animation fps when running on AC power. Valid values: 10, 15, 30, 60.
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub tick_rate_ac: u32,
    /// Animation fps when running on battery power. Valid values: 10, 15, 30, 60.
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub tick_rate_battery: u32,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            sprite_size: 150,
            font_size: 14,
            language: None,
            tick_rate_ac: 30,
            tick_rate_battery: 15,
        }
    }
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone)]
#[serde(default)]
pub struct SpeechConfig {
    /// Set to false to silence all characters.
    pub enabled: bool,
    /// Minimum seconds between speeches across all characters (global lock).
    pub speech_lock_sec: f64,
}

impl Default for SpeechConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            speech_lock_sec: 30.0,
        }
    }
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct WeatherConfig {
    /// Set to false to disable weather fetching entirely.
    pub enabled: bool,
    /// City name resolved to lat/lon via Open-Meteo geocoding API.
    pub city: Option<String>,
    /// Optional manual latitude override (normally omitted; use `city` instead).
    /// The app does not write geocoded coordinates back to `user.toml`.
    pub latitude: Option<f64>,
    /// Optional manual longitude override (normally omitted; use `city` instead).
    pub longitude: Option<f64>,
}

impl Default for WeatherConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            city: None,
            latitude: None,
            longitude: None,
        }
    }
}

/// Per-species startup spawn counts (0–5 each). Applied on launch only; menu add/remove is runtime-only.
#[derive(serde::Deserialize, serde::Serialize, Debug, Clone)]
#[serde(default)]
pub struct CharactersConfig {
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub bearded_dragon: u32,
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub pond_turtle: u32,
    #[serde(deserialize_with = "deserialize_u32_lossy")]
    pub leopard_gecko: u32,
}

impl Default for CharactersConfig {
    fn default() -> Self {
        Self {
            bearded_dragon: 1,
            pond_turtle: 1,
            leopard_gecko: 1,
        }
    }
}

const MAX_STARTUP_COUNT: u32 = 5;

impl CharactersConfig {
    /// Clamp a raw count to the valid startup range (manual `user.toml` edits may exceed slider limits).
    fn clamp_count(n: u32) -> u32 {
        n.min(MAX_STARTUP_COUNT)
    }

    /// Resolved per-species counts after clamping and the all-zero fallback (1 bearded dragon).
    pub fn resolved_counts(&self) -> (u32, u32, u32) {
        let bd = Self::clamp_count(self.bearded_dragon);
        let pt = Self::clamp_count(self.pond_turtle);
        let lg = Self::clamp_count(self.leopard_gecko);
        if bd == 0 && pt == 0 && lg == 0 {
            (1, 0, 0)
        } else {
            (bd, pt, lg)
        }
    }

    /// Built-in species IDs to spawn at startup, in fixed order (BD → PT → LG).
    pub fn startup_species_ids(&self) -> Vec<&'static str> {
        let (bd, pt, lg) = self.resolved_counts();
        let mut ids = Vec::with_capacity((bd + pt + lg) as usize);
        for _ in 0..bd {
            ids.push("bearded_dragon");
        }
        for _ in 0..pt {
            ids.push("pond_turtle");
        }
        for _ in 0..lg {
            ids.push("leopard_gecko");
        }
        ids
    }
}

/// Deprecated global mode (`mode = "vivarium"` in old `user.toml`).
/// Kept so existing files still parse. Water-in-foreign-windows is no longer used.
#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Free,
    Vivarium,
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct PetProfile {
    pub id: String,
    pub name: String,
    pub body_color: Option<String>,
    pub shell_color: Option<String>,
    pub skin_color: Option<String>,
    pub hue: Option<f64>,
    pub shell_hue: Option<f64>,
    pub skin_hue: Option<f64>,
    #[serde(flatten)]
    offsets: crate::pet_traits::Offsets,
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct PetsConfig {
    pub bearded_dragon: Vec<PetProfile>,
    pub pond_turtle: Vec<PetProfile>,
    pub leopard_gecko: Vec<PetProfile>,
}

/// An individual to place on the desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct Spawn {
    pub species: &'static str,
    pub profile_id: Option<String>,
    pub name: Option<String>,
    pub coat: Option<crate::coat::Coat>,
    pub(crate) individual: crate::vivarium::personality::Traits,
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, Default)]
#[serde(default)]
pub struct UserConfig {
    pub display: DisplayConfig,
    pub sync: crate::device_sync::Config,
    pub speech: SpeechConfig,
    pub weather: WeatherConfig,
    pub characters: CharactersConfig,
    pub pets: PetsConfig,
    pub vivarium: crate::vivarium::VivariumConfig,
    /// Ignored at runtime except as a one-shot enable hint when `[vivarium]` is absent.
    #[serde(default)]
    pub mode: Mode,
}

impl PetsConfig {
    fn species_mut(&mut self) -> [(&'static str, &mut Vec<PetProfile>); 3] {
        [
            ("bearded_dragon", &mut self.bearded_dragon),
            ("pond_turtle", &mut self.pond_turtle),
            ("leopard_gecko", &mut self.leopard_gecko),
        ]
    }

    /// Use the same legacy IDs as Settings and reserve every explicit ID before allocating one.
    fn repair_ids(&mut self) -> Vec<(&'static str, usize, String)> {
        let mut repairs = Vec::new();
        for (species, profiles) in self.species_mut() {
            let mut reserved: std::collections::HashSet<_> = profiles.iter().map(|p| p.id.clone()).collect();
            let mut seen = std::collections::HashSet::new();
            for (index, profile) in profiles.iter_mut().enumerate() {
                if !profile.id.trim().is_empty() && seen.insert(profile.id.clone()) {
                    continue;
                }
                let mut id = format!("legacy-{index}");
                while !reserved.insert(id.clone()) {
                    id.push('-');
                }
                profile.id = id.clone();
                repairs.push((species, index, id));
            }
        }
        repairs
    }

    fn profiles(&self, species: &str) -> &[PetProfile] {
        match species {
            "bearded_dragon" => &self.bearded_dragon,
            "pond_turtle" => &self.pond_turtle,
            _ => &self.leopard_gecko,
        }
    }
}

impl UserConfig {
    /// Animals for a cold start. Named profiles come first, in list order.
    pub fn startup_spawns(&self) -> Vec<Spawn> {
        let (bd, pt, lg) = self.characters.resolved_counts();
        let mut rng = rand::rng();
        let mut spawns = Vec::new();
        for (species, count) in [("bearded_dragon", bd), ("pond_turtle", pt), ("leopard_gecko", lg)] {
            let mut named = self.named_spawns(species);
            spawns.extend((0..count).map(|_| {
                named.next().unwrap_or_else(|| random_spawn(species, &mut rng))
            }));
        }
        spawns
    }

    pub fn keyed_startup_spawns(&self) -> Vec<(String, Spawn)> {
        let mut anonymous = std::collections::HashMap::new();
        self.startup_spawns().into_iter().map(|spawn| {
            let key = match &spawn.profile_id {
                Some(id) => format!("{}/profile/{id}", spawn.species),
                None => {
                    let ordinal = anonymous.entry(spawn.species).or_insert(0);
                    *ordinal += 1;
                    format!("{}/anonymous/{ordinal}", spawn.species)
                }
            };
            (key, spawn)
        }).collect()
    }

    /// The next available profile for this species, or a random built-in color.
    pub fn next_spawn(&self, species: &'static str, active: &[&str]) -> Spawn {
        self.named_spawns(species)
            .find(|spawn| spawn.profile_id.as_deref().is_some_and(|id| !active.contains(&id)))
            .unwrap_or_else(|| random_spawn(species, &mut rand::rng()))
    }

    pub(crate) fn named_spawns(&self, species: &'static str) -> impl Iterator<Item = Spawn> + '_ {
        let profiles = self.pets.profiles(species);
        let mut used_ids = std::collections::HashSet::new();
        profiles.iter().enumerate()
            .filter_map(move |(index, profile)| {
                let id = if !profile.id.trim().is_empty() && used_ids.insert(profile.id.as_str()) {
                    profile.id.clone()
                } else {
                    format!("legacy-{index}")
                };
                if profile.name.trim().is_empty() {
                    return None;
                }
                let coat = match species {
                    "bearded_dragon" => Some(crate::coat_palette::dragon(
                        profile.body_color.as_deref(), profile.hue,
                    )),
                    "pond_turtle" => Some(crate::coat_palette::turtle(
                        profile.shell_color.as_deref(), profile.shell_hue,
                        profile.skin_color.as_deref(), profile.skin_hue,
                    )),
                    _ => None,
                };
                Some(Spawn {
                    species,
                    profile_id: Some(id),
                    name: Some(profile.name.clone()),
                    individual: profile.offsets.traits(),
                    coat,
                })
            })
    }
}

fn random_spawn(species: &'static str, rng: &mut impl rand::Rng) -> Spawn {
    use crate::coat::Coat;
    use crate::coat_palette::Region;

    let coat = match species {
        "bearded_dragon" => Some(Coat::DragonColor(Region::Dragon.random(rng))),
        "pond_turtle" => Some(Coat::TurtleColor {
            shell: Region::Shell.random(rng),
            skin: Region::Skin.random(rng),
        }),
        _ => None,
    };
    let individual = crate::pet_traits::Offsets::anonymous(rng);
    Spawn { species, profile_id: None, name: None, coat, individual }
}

// ---- Path resolution ----

/// Returns the path to the PetitMates application support directory.
/// Creates the directory if it does not exist.
pub fn app_support_dir() -> Option<PathBuf> {
    let base = dirs::data_local_dir()?;
    let dir = base.join("PetitMates");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Returns the path to `user.toml`.
pub fn user_config_path() -> Option<PathBuf> {
    Some(app_support_dir()?.join("user.toml"))
}

fn ensure_config(path: &Path) -> std::io::Result<()> {
    if path.try_exists()? {
        return Ok(());
    }
    match crate::storage::create(path, DEFAULT_TOML.as_bytes()) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

/// Engine-written Vivarium geometry. Preserve comments and unrelated keys.
pub fn write_vivarium_origin(origin_x: f64, origin_y: f64) {
    let Some(path) = user_config_path() else {
        return;
    };
    if let Err(e) = patch_vivarium(&path, |table| {
        table["origin_x"] = toml_edit::value(origin_x);
        table["origin_y"] = toml_edit::value(origin_y);
    }) {
        eprintln!("[user_config] Cannot save cage position: {e}");
    }
}

fn patch_vivarium(path: &Path, edit: impl FnOnce(&mut toml_edit::Table)) -> std::io::Result<()> {
    let _guard = WRITER.lock().unwrap();
    ensure_config(path)?;
    let src = std::fs::read_to_string(path)?;
    let mut doc: toml_edit::DocumentMut = src.parse().map_err(std::io::Error::other)?;
    if !doc.as_table().contains_key("vivarium") {
        doc["vivarium"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let table = doc["vivarium"].as_table_mut()
        .ok_or_else(|| std::io::Error::other("[vivarium] is not a table"))?;
    edit(table);
    crate::storage::replace(path, src.as_bytes(), doc.to_string().as_bytes())
}

// ---- Language resolution ----

/// Resolves `display.language` for runtime UI and speech.
///
/// `None`, empty, or `"os"` follows the OS preferred language (`"ja"` or `"en"`).
pub fn resolve_display_language(lang: &Option<String>) -> String {
    match lang.as_deref() {
        None | Some("") | Some("os") => detect_system_language(),
        Some(code) => code.to_string(),
    }
}

#[cfg(target_os = "macos")]
fn detect_system_language() -> String {
    use objc2_foundation::NSLocale;
    let langs = NSLocale::preferredLanguages();
    for i in 0..langs.len() {
        let tag: String = langs.objectAtIndex(i).to_string();
        if tag.starts_with("ja") {
            return "ja".to_owned();
        }
        if tag.starts_with("en") {
            return "en".to_owned();
        }
    }
    "en".to_owned()
}

#[cfg(target_os = "windows")]
fn detect_system_language() -> String {
    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::Globalization::GetUserPreferredUILanguages;

    const MUI_LANGUAGE_NAME: u32 = 0x08;
    unsafe {
        let mut num_langs: u32 = 0;
        let mut buf_size: u32 = 0;
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut num_langs,
            std::ptr::null_mut(),
            &mut buf_size,
        );
        if buf_size == 0 {
            return "en".to_owned();
        }
        let mut buf: Vec<u16> = vec![0; buf_size as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut num_langs,
            buf.as_mut_ptr(),
            &mut buf_size,
        ) == FALSE
        {
            return "en".to_owned();
        }
        for segment in buf.split(|&c| c == 0) {
            if segment.is_empty() {
                continue;
            }
            let tag = String::from_utf16_lossy(segment);
            if tag.starts_with("ja") {
                return "ja".to_owned();
            }
            if tag.starts_with("en") {
                return "en".to_owned();
            }
        }
        "en".to_owned()
    }
}

// ---- Load / save ----

const DEFAULT_TOML: &str = r##"[display]
sprite_size       = 150   # character size in pixels
font_size         = 14    # speech bubble font size in points
tick_rate_ac      = 30    # animation fps on AC power: 10, 15, 30, or 60
tick_rate_battery = 15    # animation fps on battery: 10, 15, 30, or 60
# language  = "os"   # "os" (default), "en", or "ja"

[speech]
enabled         = true    # set to false to silence all characters
speech_lock_sec = 30.0    # minimum seconds between speeches (global)

[weather]
enabled = true
# city = "Tokyo"   # uncomment and set your city name

[characters]
bearded_dragon = 1   # startup count per species (0–5); all zero → 1 bearded dragon
pond_turtle    = 1
leopard_gecko  = 1

[vivarium]
enabled         = true    # show the glass-cage home window
keep_opaque_on_hover = false
z_order         = "normal"  # "desktop" (behind windows), "normal", or "front"
display_scale   = 0.5
hide_clock      = false
habitat         = "dry"   # "dry" or "pond"
logical_w       = 1280     # snapped to 16 px
logical_h       = 640
# origin_x / origin_y are written by dragging the cage (native screen points)

[vivarium.back]
kind    = "gradient"   # "solid" or "gradient"
color   = "#000000"    # default black: opacity darkens, it does not wash white
color2  = "#000000"
opacity = 0.0          # 0 = glass-only ND; raise to dim the back further
"##;

/// Loads `user.toml` from the application support directory.
/// If the file does not exist, creates it with default values and returns defaults.
/// On read/parse failure, logs to stderr, shows a one-shot native warning dialog,
/// and returns defaults.
pub fn load() -> UserConfig {
    let path = match user_config_path() {
        Some(p) => p,
        None => {
            eprintln!("[user_config] could not resolve app support dir, using defaults");
            return UserConfig::default();
        }
    };

    if let Err(e) = ensure_config(&path) {
        eprintln!("[user_config] Cannot initialize user.toml: {e}");
        warn_config_load_failed(&path, &e.to_string());
        return UserConfig::default();
    }

    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[user_config] failed to read user.toml: {e}");
            warn_config_load_failed(&path, &format!("{e}"));
            return UserConfig::default();
        }
    };

    match toml::from_str::<UserConfig>(&text) {
        Ok(mut cfg) => {
            if let Err(e) = migrate_profiles(&mut cfg, &path, &text) {
                eprintln!("[user_config] Cannot migrate pet profiles: {e}");
            }
            apply_legacy_mode(&mut cfg, &text);
            cfg.vivarium.clamp();
            cfg
        }
        Err(e) => {
            eprintln!("[user_config] failed to parse user.toml: {e}");
            warn_config_load_failed(&path, &format!("{e}"));
            UserConfig::default()
        }
    }
}

/// Commit repaired IDs and their missing adjustments together, preserving unrelated edits.
fn migrate_profiles(cfg: &mut UserConfig, path: &Path, text: &str) -> std::io::Result<()> {
    let _guard = WRITER.lock().unwrap();
    if let Some(prepared) = prepare_profiles(cfg, path, text)? {
        crate::storage::replace(path, text.as_bytes(), prepared.as_bytes())?;
    }
    Ok(())
}

fn prepare_profiles(cfg: &mut UserConfig, path: &Path, text: &str) -> std::io::Result<Option<String>> {
    let repairs = cfg.pets.repair_ids();
    let needs_traits = |p: &PetProfile| !p.name.trim().is_empty() && !p.offsets.complete();
    if repairs.is_empty()
        && !cfg.pets.species_mut().into_iter().any(|(_, rows)| rows.iter().any(needs_traits))
    {
        return Ok(None);
    }
    let root = path.parent().ok_or_else(|| std::io::Error::other("Missing profile directory"))?;
    let bindings = crate::device_sync::profile_bindings(root, &cfg.sync.folder)?;
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(std::io::Error::other)?;
    for (species, index, id) in repairs {
        doc["pets"][species][index]["id"] = toml_edit::value(id);
    }
    for (species, profiles) in cfg.pets.species_mut() {
        for (index, profile) in profiles.iter_mut().enumerate() {
            if !needs_traits(profile) {
                continue;
            }
            let defaults = bindings.defaults(species, &profile.id);
            profile.offsets.initialize(defaults, &mut doc["pets"][species][index]);
        }
    }
    Ok(Some(doc.to_string()))
}

fn apply_legacy_mode(cfg: &mut UserConfig, text: &str) {
    if !text.contains("[vivarium]") && cfg.mode == Mode::Vivarium {
        cfg.vivarium.enabled = true;
    }
}

/// Native warning when `user.toml` could not be loaded (startup only in practice).
fn warn_config_load_failed(path: &Path, detail: &str) {
    let path_str = path.display();
    let ja = detect_system_language() == "ja";
    let (title, message) = if ja {
        (
            "設定を読み込めませんでした",
            format!(
                "user.toml を読み込めなかったため、デフォルト設定で起動します。\n\n\
                 ファイル: {path_str}\n\
                 {detail}\n\n\
                 Option を押しながらメニューの「設定ファイルを開く」で修正するか、\
                 設定ウィンドウで内容を直してください。"
            ),
        )
    } else {
        (
            "Could Not Load Settings",
            format!(
                "Could not load user.toml — starting with default settings.\n\n\
                 File: {path_str}\n\
                 {detail}\n\n\
                 Hold Option and choose Open Settings File from the menu to edit, \
                 or open Settings to fix the file."
            ),
        )
    };
    show_native_error(title, &message);
}

/// Path to the Settings binary bundled next to the main executable.
pub fn settings_exe_path() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    #[cfg(target_os = "windows")]
    let name = "Settings.exe";
    #[cfg(not(target_os = "windows"))]
    let name = "settings";
    let path = dir.join(name);
    path.exists().then_some(path)
}

/// Launches the settings window for `user.toml`.
pub fn launch_settings_ui(host_dir: Option<&std::path::Path>) {
    let Some(settings) = settings_exe_path() else {
        show_settings_error(
            "Settings Unavailable",
            "Settings was not found next to the application.\n\
             Reinstall Petit Mates.",
        );
        return;
    };

    let path = match user_config_path() {
        Some(p) => p,
        None => {
            show_settings_error(
                "Settings Unavailable",
                "Could not resolve the Application Support directory for user.toml.",
            );
            return;
        }
    };

    if let Err(e) = ensure_config(&path) {
        show_settings_error("Settings Unavailable", &format!("Could not open user.toml:\n{e}"));
        return;
    }

    let start_watcher = {
        let mut active = SETTINGS_WATCHER_ACTIVE.lock().unwrap();
        if *active {
            false
        } else {
            *active = true;
            true
        }
    };

    let before = std::fs::read(&path).ok();
    let mut command = Command::new(&settings);
    command.arg(&path);
    if let Some(dir) = host_dir {
        command.arg("--host-dir").arg(dir);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            if start_watcher {
                *SETTINGS_WATCHER_ACTIVE.lock().unwrap() = false;
            }
            show_settings_error(
                "Settings Unavailable",
                &format!("Failed to launch Settings:\n{e}"),
            );
            return;
        }
    };

    if start_watcher {
        std::thread::spawn(move || {
            let _ = child.wait();
            let change = settings_change(before.as_deref(), std::fs::read(&path).ok().as_deref());
            *SETTINGS_WATCHER_ACTIVE.lock().unwrap() = false;
            match change {
                SettingsChange::None => {}
                SettingsChange::Zoom(scale) => *PENDING_ZOOM.lock().unwrap() = Some(scale),
                SettingsChange::Restart => restart_after_settings_closed(),
            }
        });
    }
}

pub(crate) fn settings_open() -> bool {
    *SETTINGS_WATCHER_ACTIVE.lock().unwrap()
}

#[derive(Debug, PartialEq)]
enum SettingsChange {
    None,
    Zoom(f64),
    Restart,
}

fn settings_change(before: Option<&[u8]>, after: Option<&[u8]>) -> SettingsChange {
    if before == after {
        return SettingsChange::None;
    }
    fn settings(bytes: Option<&[u8]>) -> Option<(toml::Table, f64)> {
        let mut table: toml::Table = toml::from_str(std::str::from_utf8(bytes?).ok()?).ok()?;
        table.remove("schema_version");
        table.remove("sync");
        let mut zoom = crate::vivarium::DEFAULT_ZOOM;
        if let Some(v) = table.get_mut("vivarium").and_then(toml::Value::as_table_mut) {
            if let Some(value) = v.remove("display_scale") {
                zoom = value.try_into::<f64>().ok()?;
                if !zoom.is_finite() {
                    return None;
                }
                zoom = zoom.clamp(crate::vivarium::MIN_ZOOM, crate::vivarium::MAX_ZOOM);
            }
            if v.is_empty() {
                table.remove("vivarium");
            }
        }
        if let Some(pets) = table.get_mut("pets").and_then(toml::Value::as_table_mut) {
            for profiles in pets.iter_mut().filter_map(|(_, value)| value.as_array_mut()) {
                for profile in profiles.iter_mut().filter_map(toml::Value::as_table_mut) {
                    profile.remove("id");
                }
            }
        }
        Some((table, zoom))
    }
    match (settings(before), settings(after)) {
        (Some((a, old)), Some((b, new))) if a == b => {
            if old == new { SettingsChange::None } else { SettingsChange::Zoom(new) }
        }
        _ => SettingsChange::Restart,
    }
}

/// Relaunch the main app after the settings window exits (reloads `user.toml` at startup).
fn restart_after_settings_closed() {
    #[cfg(target_os = "macos")]
    {
        // Main thread spawns the replacement and removes the status item before exit.
        // Do not use exec() here — same PID breaks Control Center menu bar registration.
        request_main_loop_exit();
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let Ok(exe) = std::env::current_exe() else {
            eprintln!("[user_config] restart: could not resolve current_exe");
            request_main_loop_exit();
            return;
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        match Command::new(&exe).env(RESTART_ENV, "1").args(&args).spawn() {
            Ok(_) => request_main_loop_exit(),
            Err(e) => {
                eprintln!("[user_config] restart spawn failed: {e}");
                request_main_loop_exit();
            }
        }
    }
}

fn request_main_loop_exit() {
    RESTART_REQUESTED.store(true, Ordering::SeqCst);
}

/// Opens `user.toml` in the system default text editor.
pub fn open_in_editor() {
    let Some(path) = user_config_path() else {
        return;
    };
    if let Err(e) = ensure_config(&path) {
        show_settings_error("Settings Unavailable", &e.to_string());
        return;
    }
    open_path_in_editor(&path);
}

fn open_path_in_editor(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // The path is absolute and NUL-terminated. No shell command is constructed.
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                windows_sys::w!("open"),
                file.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            eprintln!("[user_config] Cannot open the default editor: {}", result as isize);
        }
    }
}

fn show_native_error(title: &str, message: &str) {
    #[cfg(target_os = "macos")]
    show_native_error_macos(title, message);
    #[cfg(target_os = "windows")]
    show_native_error_windows(title, message);
}

fn show_settings_error(title: &str, message: &str) {
    show_native_error(title, message);
}

#[cfg(target_os = "macos")]
fn show_native_error_macos(title: &str, message: &str) {
    let script = format!(
        r#"display alert "{}" message "{}" as critical buttons {{"OK"}} default button "OK""#,
        escape_applescript_string(title),
        escape_applescript_string(message),
    );
    let _ = Command::new("osascript").arg("-e").arg(script).spawn();
}

#[cfg(target_os = "windows")]
fn show_native_error_windows(title: &str, message: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
    }

    let text = to_wide(&message.replace('\n', "\r\n"));
    let caption = to_wide(title);
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(target_os = "macos")]
fn escape_applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod personality_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_patch_preserves_comments_and_rejects_stale_or_unreadable_input() {
        let path = std::env::temp_dir().join(format!("{}.toml", uuid::Uuid::new_v4()));
        let set = |table: &mut toml_edit::Table| table["origin_x"] = toml_edit::value(20.0);
        for bad in [b"\xff".as_slice(), b"[unfinished", b"vivarium = 1"] {
            std::fs::write(&path, bad).unwrap();
            assert!(patch_vivarium(&path, set).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
        let src = "# Keep\n[display]\nscale = 2\n[vivarium]\norigin_y = 42.0\n";
        std::fs::write(&path, src).unwrap();
        patch_vivarium(&path, set).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().starts_with(src));
        assert!(patch_vivarium(&path, |_| std::fs::write(&path, "# New").unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# New");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn startup_keys_survive_profile_edits_and_keep_anonymous_slots_separate() {
        let text = r#"
[characters]
pond_turtle = 0
leopard_gecko = 0
bearded_dragon = 5
[pets]
bearded_dragon = [{name="A"}, {name="B", id="legacy-0"}, {name="C", id="legacy-0"}]
"#;
        let mut cfg: UserConfig = toml::from_str(text).unwrap();
        assert_eq!(cfg.pets.clone().repair_ids().len(), 2);
        let path = std::env::temp_dir().join(format!("pm-profile-{}.toml", rand::random::<u64>()));
        std::fs::write(&path, text).unwrap();
        migrate_profiles(&mut cfg, &path, text).unwrap();
        let mut cfg: UserConfig = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(cfg.pets.repair_ids().is_empty());
        let keys = |cfg: &UserConfig| cfg.keyed_startup_spawns().into_iter().map(|(key, _)| key).collect::<Vec<_>>();
        let original = keys(&cfg);
        assert_eq!(original.iter().collect::<std::collections::HashSet<_>>().len(), 5);
        cfg.pets.bearded_dragon[0].name = "Renamed".into();
        cfg.pets.bearded_dragon.swap(0, 1);
        let next = keys(&cfg);
        assert_eq!(next[0], original[1]);
        assert_eq!(next[1], original[0]);
        assert_eq!(next[2..], original[2..]);
        assert!(next[3].ends_with("/anonymous/1"));
        assert!(next[4].ends_with("/anonymous/2"));
    }

    #[test]
    fn named_profiles_follow_list_order_per_species_and_reuse_available_slots() {
        let mut cfg: UserConfig = toml::from_str(r#"
            [characters]
            bearded_dragon = 3
            pond_turtle = 1
            leopard_gecko = 1

            [pets]
            bearded_dragon = [
                { id = "first", name = "Mikan", body_color = "custom:0:80:90" },
                { id = "blank", name = " " },
                { id = "second", name = "Mikan", body_color = "straw" }
            ]
            pond_turtle = [{ id = "first", name = "Mikan", shell_hue = 200 }]
            leopard_gecko = [{ name = "Kohaku" }]
        "#).unwrap();

        let startup = cfg.startup_spawns();
        let ids: Vec<_> = startup.iter().map(|spawn| spawn.profile_id.as_deref()).collect();
        assert_eq!(ids, [Some("first"), Some("second"), None, Some("first"), Some("legacy-0")]);
        assert_eq!(startup[4].name.as_deref(), Some("Kohaku"));
        assert_eq!(cfg.next_spawn("bearded_dragon", &["first"]).profile_id.as_deref(), Some("second"));
        let fallback = cfg.next_spawn("bearded_dragon", &["first", "second"]);
        assert!(fallback.name.is_none() && fallback.coat.is_some());

        cfg.pets.bearded_dragon.swap(0, 2);
        cfg.pets.bearded_dragon[0].name = "Renamed".to_owned();
        assert_eq!(cfg.next_spawn("bearded_dragon", &[]).name.as_deref(), Some("Renamed"));
        assert_eq!(cfg.next_spawn("bearded_dragon", &["second"]).profile_id.as_deref(), Some("first"));
        assert_eq!(cfg.next_spawn("pond_turtle", &[]).profile_id.as_deref(), Some("first"));
    }

    #[test]
    fn zoom_control_matches_the_runtime_and_default_file() {
        use crate::vivarium::{DEFAULT_ZOOM, MAX_ZOOM, MIN_ZOOM};
        let schema: toml::Value = toml::from_str(include_str!("../schema.toml")).unwrap();
        let mut controls = Vec::new();
        for tab in schema["tabs"].as_array().unwrap() {
            if let Some(fields) = tab.get("fields").and_then(toml::Value::as_array) {
                for field in fields {
                    if field.get("key").and_then(toml::Value::as_str)
                        == Some("vivarium.display_scale")
                    {
                        assert_eq!(tab["id"].as_str(), Some("display"));
                        controls.push(field);
                    }
                }
            }
        }
        assert_eq!(controls.len(), 1, "Zoom must have exactly one control");
        let zoom = controls[0];
        assert_eq!(zoom["widget"].as_str(), Some("drag_value"));
        assert_eq!(zoom["step"].as_float(), Some(0.005));
        assert_eq!(zoom["min"].as_float(), Some(MIN_ZOOM));
        assert_eq!(zoom["max"].as_float(), Some(MAX_ZOOM));
        assert_eq!(zoom["initial"].as_float(), Some(DEFAULT_ZOOM));
        let defaults: UserConfig = toml::from_str(DEFAULT_TOML).unwrap();
        assert_eq!(defaults.vivarium.display_scale, DEFAULT_ZOOM);
    }

    // Run against the actual Settings executable after packaging. A platform
    // recipe used to append a second tab that rounded zoom on a read-only visit.
    #[test]
    #[ignore = "Set SETTINGS_BINARY to the packaged Settings executable"]
    fn packaged_settings_uses_one_zoom_control() {
        let path = std::env::var_os("SETTINGS_BINARY").expect("Missing SETTINGS_BINARY");
        let binary = std::fs::read(path).unwrap();
        let schema = include_bytes!("../schema.toml");
        // The palette and Settings can each embed the same schema. Every zoom
        // key must belong to a complete copy of the shared schema.
        let count = |bytes: &[u8]| binary.windows(bytes.len()).filter(|w| *w == bytes).count();
        let copies = count(schema);
        assert!(copies > 0, "Packaged schema missing");
        assert_eq!(count(b"vivarium.display_scale"), copies);
    }

    #[test]
    fn zoom_only_changes_keep_the_live_pets() {
        let original = Some(b"[vivarium]\ndisplay_scale = 0.625".as_slice());
        let zoom = Some(b"[vivarium]\ndisplay_scale = 1.25".as_slice());
        let mixed = Some(b"[vivarium]\ndisplay_scale = 1.25\nenabled = false".as_slice());
        assert_eq!(settings_change(original, original), SettingsChange::None);
        assert_eq!(settings_change(original, zoom), SettingsChange::Zoom(1.25));
        assert_eq!(settings_change(original, Some(b"")), SettingsChange::Zoom(0.5));
        assert_eq!(settings_change(original, mixed), SettingsChange::Restart);
    }

    #[test]
    fn saved_profile_edits_restart_running_pets() {
        let before = Some(br#"[pets]
bearded_dragon = [{name = "A", body_color = "original"}]
"#.as_slice());
        let migrated = Some(br#"schema_version = 1
[pets]
bearded_dragon = [{name = "A", body_color = "original", id = "legacy-0"}]
"#.as_slice());
        let edited = Some(br#"schema_version = 1
[pets]
bearded_dragon = [{name = "A", body_color = "custom:230:80:90", id = "legacy-0"}]
"#.as_slice());
        assert_eq!(settings_change(before, before), SettingsChange::None);
        assert_eq!(settings_change(before, migrated), SettingsChange::None);
        assert_eq!(settings_change(migrated, edited), SettingsChange::Restart);
        let display = Some(b"[display]\nsprite_size = 200\n".as_slice());
        assert_eq!(settings_change(before, display), SettingsChange::Restart);
        let with_sync = [
            before.unwrap(),
            b"[sync]\nenabled=true\nfolder='/test/library'\n",
        ]
        .concat();
        assert_eq!(settings_change(before, Some(&with_sync)), SettingsChange::None);
    }

    #[test]
    fn characters_default_is_one_each() {
        let cfg = CharactersConfig::default();
        assert_eq!(cfg.resolved_counts(), (1, 1, 1));
        assert_eq!(
            cfg.startup_species_ids(),
            vec!["bearded_dragon", "pond_turtle", "leopard_gecko"]
        );
    }

    #[test]
    fn characters_missing_section_uses_defaults() {
        let cfg: UserConfig = toml::from_str(
            r#"[display]
sprite_size = 150
font_size = 14
"#,
        )
        .unwrap();
        assert_eq!(cfg.characters.resolved_counts(), (1, 1, 1));
    }

    #[test]
    fn characters_custom_counts() {
        let cfg: CharactersConfig = toml::from_str(
            r#"bearded_dragon = 2
pond_turtle = 0
leopard_gecko = 1"#,
        )
        .unwrap();
        assert_eq!(cfg.resolved_counts(), (2, 0, 1));
        assert_eq!(
            cfg.startup_species_ids(),
            vec!["bearded_dragon", "bearded_dragon", "leopard_gecko"]
        );
    }

    #[test]
    fn characters_all_zero_fallback() {
        let cfg: CharactersConfig = toml::from_str(
            r#"bearded_dragon = 0
pond_turtle = 0
leopard_gecko = 0"#,
        )
        .unwrap();
        assert_eq!(cfg.resolved_counts(), (1, 0, 0));
        assert_eq!(cfg.startup_species_ids(), vec!["bearded_dragon"]);
    }

    #[test]
    fn characters_clamp_manual_overflow() {
        let cfg: CharactersConfig = toml::from_str(
            r#"bearded_dragon = 99
pond_turtle = 0
leopard_gecko = 0"#,
        )
        .unwrap();
        assert_eq!(cfg.resolved_counts(), (5, 0, 0));
        assert_eq!(cfg.startup_species_ids().len(), 5);
    }

    #[test]
    fn characters_accepts_float_values() {
        let cfg: CharactersConfig = toml::from_str(
            r#"bearded_dragon = 2.0
pond_turtle = 0.0
leopard_gecko = 1.0"#,
        )
        .unwrap();
        assert_eq!(cfg.resolved_counts(), (2, 0, 1));
    }
}
