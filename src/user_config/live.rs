//! One commit point for the bundled editor and future in-process editors.
//! File IO and validation happen on the session thread, never on a frame.
use super::{Spawn, UserConfig, WeatherConfig};
use crate::vivarium::ZOrder;
use std::{collections::HashMap, path::Path, sync::Mutex};
use toml::{Table, Value};
use toml_edit::{DocumentMut, Item};

const SPECIES: [&str; 3] = ["bearded_dragon", "pond_turtle", "leopard_gecko"];
const STARTUP: &[&str] = &[
    "vivarium.enabled",
    "vivarium.restore_startup_placement",
    "characters.bearded_dragon",
    "characters.pond_turtle",
    "characters.leopard_gecko",
];
const LIVE: &[&str] = &[
    "display.language",
    "display.font_size",
    "display.tick_rate_ac",
    "display.tick_rate_battery",
    "speech.enabled",
    "speech.speech_lock_sec",
    "vivarium.hide_clock",
    "vivarium.keep_opaque_on_hover",
    "weather.city",
    "weather.enabled",
    "sync.folder",
    "sync.enabled",
];
const DEFERRED: &[&str] = &[
    "display.sprite_size",
    "vivarium.display_scale",
    "vivarium.z_order",
    "pets.bearded_dragon",
    "pets.pond_turtle",
    "pets.leopard_gecko",
];

#[derive(Debug, Default)]
pub(crate) struct Changes {
    pub feedback: Option<std::sync::mpsc::Sender<bool>>,
    pub language: Option<Option<String>>,
    pub font_size: Option<u32>,
    pub rates: Option<(u32, u32)>,
    pub speech: Option<super::SpeechConfig>,
    pub hide_clock: Option<bool>,
    pub opaque: Option<bool>,
    pub size: Option<u32>,
    pub zoom: Option<f64>,
    pub level: Option<ZOrder>,
    pub weather: Option<WeatherConfig>,
    pub sync: Option<crate::device_sync::Config>,
    pub profiles: HashMap<(&'static str, String), Option<Spawn>>,
}

impl Changes {
    fn record(&mut self, old: &UserConfig, new: &UserConfig) {
        macro_rules! field {
            ($target:ident, $section:ident.$key:ident) => {
                if old.$section.$key != new.$section.$key {
                    self.$target = Some(new.$section.$key.clone());
                }
            };
        }
        field!(language, display.language);
        field!(font_size, display.font_size);
        field!(size, display.sprite_size);
        field!(hide_clock, vivarium.hide_clock);
        field!(opaque, vivarium.keep_opaque_on_hover);
        field!(zoom, vivarium.display_scale);
        field!(level, vivarium.z_order);
        let rates = |c: &UserConfig| (c.display.tick_rate_ac, c.display.tick_rate_battery);
        if rates(old) != rates(new) {
            self.rates = Some(rates(new));
        }
        if old.speech.enabled != new.speech.enabled
            || old.speech.speech_lock_sec != new.speech.speech_lock_sec
        {
            self.speech = Some(new.speech.clone());
        }
        if old.weather != new.weather {
            self.weather = Some(new.weather.clone());
        }
        if old.sync != new.sync {
            self.sync = Some(new.sync.clone());
        }
        for species in SPECIES {
            let index = |cfg: &UserConfig| {
                cfg.named_spawns(species)
                    .map(|s| (s.profile_id.clone().unwrap(), s))
                    .collect::<HashMap<_, _>>()
            };
            let before = index(old);
            let after = index(new);
            for (id, pet) in before {
                if after.get(&id) != Some(&pet) {
                    self.profiles
                        .insert((species, id.clone()), after.get(&id).cloned());
                }
            }
        }
    }
}

static QUEUE: Mutex<Option<Changes>> = Mutex::new(None);

pub(crate) fn take() -> Option<Changes> {
    QUEUE.try_lock().ok()?.take()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Invalid,
    Conflict,
    Read,
    Write,
}
type Result<T> = std::result::Result<T, Error>;

fn validate(text: &str) -> Result<UserConfig> {
    use crate::coat_palette::Region;
    let raw: Table = toml::from_str(text).map_err(|_| Error::Invalid)?;
    let mut cfg: UserConfig = toml::from_str(text).map_err(|_| Error::Invalid)?;
    let d = &cfg.display;
    let c = &cfg.characters;
    let counts = [c.bearded_dragon, c.pond_turtle, c.leopard_gecko];
    if !(80..=300).contains(&d.sprite_size)
        || !(8..=32).contains(&d.font_size)
        || !matches!(d.language.as_deref(), None | Some("os" | "ja" | "en"))
        || ![d.tick_rate_ac, d.tick_rate_battery]
            .iter()
            .all(|n| matches!(n, 10 | 15 | 30 | 60))
        || !(5.0..=120.0).contains(&cfg.speech.speech_lock_sec)
        || !(crate::vivarium::MIN_ZOOM..=crate::vivarium::MAX_ZOOM)
            .contains(&cfg.vivarium.display_scale)
        || counts == [0; 3]
        || counts.iter().any(|n| *n > super::MAX_STARTUP_COUNT)
    {
        return Err(Error::Invalid);
    }
    for section in ["characters", "display"] {
        if let Some(table) = raw.get(section).and_then(Value::as_table) {
            for (key, value) in table {
                if matches!(
                    key.as_str(),
                    "sprite_size" | "font_size" | "tick_rate_ac" | "tick_rate_battery"
                ) || SPECIES.contains(&key.as_str())
                {
                    if value.as_float().is_some_and(|n| n.fract() != 0.) {
                        return Err(Error::Invalid);
                    }
                }
            }
        }
    }
    for species in SPECIES {
        let mut ids = std::collections::HashSet::new();
        for row in raw
            .get("pets")
            .and_then(|p| p.get(species))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(id) = row
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                if !ids.insert(id) {
                    return Err(Error::Invalid);
                }
            }
            for key in crate::pet_traits::FIELDS {
                if let Some(value) = row.get(key) {
                    value
                        .as_float()
                        .or_else(|| value.as_integer().map(|v| v as f64))
                        .and_then(crate::pet_traits::valid_offset)
                        .ok_or(Error::Invalid)?;
                }
            }
            for (key, region) in [
                ("body_color", Region::Dragon),
                ("shell_color", Region::Shell),
                ("skin_color", Region::Skin),
            ] {
                if row
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !region.accepts(v))
                {
                    return Err(Error::Invalid);
                }
            }
        }
    }
    super::apply_legacy_mode(&mut cfg, text);
    Ok(cfg)
}

fn get<'a>(t: &'a Table, key: &str) -> Option<&'a Value> {
    match key.split_once('.') {
        Some((group, name)) => t.get(group)?.get(name),
        None => t.get(key),
    }
}

// A concurrent edit to a different profile, or a different field on the
// same profile, must survive a reorder. Never match records by name or row.
fn merge_profiles(
    base: &Value,
    draft: &Value,
    disk: &Value,
    proposed: &Item,
    current: &Item,
) -> Result<Item> {
    fn rows(v: &Value) -> Result<Vec<(&str, &Table)>> {
        v.as_array()
            .ok_or(Error::Conflict)?
            .iter()
            .map(|r| {
                let id = r
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or(Error::Conflict)?;
                Ok((id, r.as_table().ok_or(Error::Conflict)?))
            })
            .collect()
    }
    let b = rows(base)?;
    let d = rows(draft)?;
    let c = rows(disk)?;
    fn ids<'a>(rows: &[(&'a str, &Table)]) -> Vec<&'a str> {
        rows.iter().map(|r| r.0).collect()
    }
    let order = if ids(&d) == ids(&b) {
        ids(&c)
    } else if ids(&c) == ids(&b) || ids(&c) == ids(&d) {
        ids(&d)
    } else {
        return Err(Error::Conflict);
    };
    for (id, original) in &b {
        let ours = d.iter().find(|r| r.0 == *id);
        let theirs = c.iter().find(|r| r.0 == *id);
        match (ours, theirs) {
            (None, Some((_, v))) | (Some((_, v)), None) if v != original => {
                return Err(Error::Conflict);
            }
            _ => {}
        }
    }
    let mut merged = toml_edit::ArrayOfTables::new();
    for id in order {
        let ours = d.iter().position(|r| r.0 == id);
        let theirs = c.iter().position(|r| r.0 == id);
        let orig = b.iter().find(|r| r.0 == id).map(|r| r.1);
        let mut row = match (ours, theirs) {
            (_, Some(j)) => current[j].clone(),
            (Some(i), None) => proposed[i].clone(),
            _ => return Err(Error::Conflict),
        }
        .into_table()
        .map_err(|_| Error::Conflict)?;
        if let (Some(i), Some(j)) = (ours, theirs) {
            let edited = d[i].1;
            let latest = c[j].1;
            let Some(orig) = orig else {
                if edited != latest {
                    return Err(Error::Conflict);
                }
                merged.push(row);
                continue;
            };
            for key in orig.keys().chain(edited.keys()) {
                if edited.get(key) == orig.get(key) || edited.get(key) == latest.get(key) {
                    continue;
                }
                if latest.get(key) != orig.get(key) {
                    return Err(Error::Conflict);
                }
                if let Some(value) = proposed[i].get(key) {
                    row.insert(key, value.clone());
                } else {
                    row.remove(key);
                }
            }
        }
        merged.push(row);
    }
    Ok(Item::ArrayOfTables(merged))
}

fn merge(base: &str, draft: &str, disk: &str) -> Result<String> {
    let parse = |text: &str| toml::from_str::<Table>(text).map_err(|_| Error::Invalid);
    let (b, d, c) = (parse(base)?, parse(draft)?, parse(disk)?);
    let proposed = draft.parse::<DocumentMut>().map_err(|_| Error::Invalid)?;
    let mut current = disk.parse::<DocumentMut>().map_err(|_| Error::Invalid)?;
    for &key in STARTUP
        .iter()
        .chain(LIVE)
        .chain(DEFERRED)
        .chain(&["schema_version"])
    {
        let (old, new, latest) = (get(&b, key), get(&d, key), get(&c, key));
        if old == new || latest == new {
            continue;
        }
        let Some((group, field)) = key.split_once('.') else {
            if old != latest || new.and_then(Value::as_integer) != Some(1) {
                return Err(Error::Conflict);
            }
            current[key] = proposed[key].clone();
            continue;
        };
        let item = proposed.get(group).and_then(|t| t.get(field));
        let update = if old != latest {
            match (old, new, latest, item) {
                (Some(b), Some(d), Some(c), Some(p)) if group == "pets" => {
                    Some(merge_profiles(b, d, c, p, &current[group][field])?)
                }
                _ => return Err(Error::Conflict),
            }
        } else {
            item.cloned()
        };
        if current.get(group).is_none() {
            current[group] = Item::Table(toml_edit::Table::new());
        }
        let table = current[group].as_table_like_mut().ok_or(Error::Invalid)?;
        if let Some(mut value) = update {
            if let (Some(old), Some(new)) = (
                table.get(field).and_then(Item::as_value),
                value.as_value_mut(),
            ) {
                *new.decor_mut() = old.decor().clone();
            }
            table.insert(field, value);
        } else {
            table.remove(field);
        }
    }
    let result = current.to_string();
    Ok(if parse(&result)? == c {
        disk.to_owned()
    } else {
        result
    })
}

fn commit(
    path: &Path,
    base: &str,
    draft: &str,
    queue: &Mutex<Option<Changes>>,
    feedback: Option<std::sync::mpsc::Sender<bool>>,
) -> Result<String> {
    let _writer = super::WRITER.lock().unwrap();
    let disk = std::fs::read_to_string(path).map_err(|_| Error::Read)?;
    let old: UserConfig = toml::from_str(&disk).map_err(|_| Error::Invalid)?;
    let text = merge(base, draft, &disk)?;
    let mut new = validate(&text)?;
    let accepted = super::prepare_profiles(&mut new, path, &text)
        .map_err(|_| Error::Write)?
        .unwrap_or(text);
    if accepted != disk {
        crate::storage::replace(path, disk.as_bytes(), accepted.as_bytes())
            .map_err(|_| Error::Write)?;
        let mut ready = queue.lock().unwrap();
        let changes = ready.get_or_insert_with(Changes::default);
        changes.record(&old, &new);
        changes.feedback = feedback;
        let removed = changes
            .profiles
            .iter()
            .filter(|(_, pet)| pet.is_none())
            .map(|((species, id), _)| format!("{species}/profile/{id}"))
            .collect::<Vec<_>>();
        drop(ready);
        if let Some(root) = path.parent()
            && crate::vivarium::startup::forget(root, &removed).is_err()
        {
            eprintln!("Cannot clear deleted pet placement");
        }
    }
    Ok(accepted)
}

pub(crate) fn save(path: &Path, base: &str, draft: &str) -> Result<(String, bool)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let accepted = commit(path, base, draft, &QUEUE, Some(tx))?;
    // This is advisory. Never keep the file lock while the UI is busy, or
    // treat a delayed frame as a failed save. A no-op drops the sender.
    let pending = match rx.recv_timeout(std::time::Duration::from_millis(200)) {
        Ok(waiting) => waiting,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => false,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => true,
    };
    Ok((accepted, pending))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Fixture(PathBuf, Mutex<Option<Changes>>);
    impl Fixture {
        fn new(text: &str) -> Self {
            let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            fs::create_dir(&root).unwrap();
            let path = root.join("user.toml");
            fs::write(&path, text).unwrap();
            Self(path, Mutex::new(None))
        }
        fn save(&self, base: &str, draft: &str) -> Result<String> {
            commit(&self.0, base, draft, &self.1, None)
        }
        fn take(&self) -> Option<Changes> {
            self.1.lock().unwrap().take()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn same_names_and_reordering_do_not_retarget_active_profiles() {
        let first = "[[pets.pond_turtle]]\nid='one'\nname='Sam'\n";
        let second = "[[pets.pond_turtle]]\nid='two'\nname='Sam'\n";
        let old = validate(&format!("{first}{second}")).unwrap();
        let mut changes = Changes::default();
        changes.record(&old, &validate(&format!("{second}{first}")).unwrap());
        assert!(changes.profiles.is_empty());
        let edited = format!(
            "{}shell_color='original'\nskin_color='custom:45:90:80'\n{}",
            second.replace("Sam", "Kay"),
            first.replace("one", "three")
        );
        changes.record(&old, &validate(&edited).unwrap());
        assert_eq!(changes.profiles.len(), 2);
        assert!(changes.profiles[&("pond_turtle", "one".into())].is_none());
        let pet = changes.profiles[&("pond_turtle", "two".into())]
            .as_ref()
            .unwrap();
        assert_eq!(pet.name.as_deref(), Some("Kay"));
        assert_eq!(
            pet.coat,
            Some(crate::coat_palette::turtle(
                Some("original"),
                None,
                Some("custom:45:90:80"),
                None
            ))
        );
    }

    #[test]
    fn every_editor_field_has_a_policy() {
        let schema: Table = toml::from_str(include_str!("../../schema.toml")).unwrap();
        let mut keys: Vec<_> = schema["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["fields"].as_array().unwrap())
            .filter_map(|f| f.get("key")?.as_str())
            .collect();
        let mut known: Vec<_> = LIVE
            .iter()
            .chain(STARTUP)
            .chain(DEFERRED)
            .copied()
            .collect();
        keys.sort();
        known.sort();
        assert_eq!(known, keys);
    }

    #[test]
    fn inline_profiles_keep_independent_edits_and_explicit_zeroes() {
        let base =
            "[pets]\npond_turtle=[{id='a',name='Sam',activity_offset=0,skin_color='gold_brown'}]\n";
        let disk = base.replace("gold_brown", "original");
        let f = Fixture::new(&disk);
        let saved = f.save(base, &base.replace("Sam", "Kai")).unwrap();
        let cfg = validate(&saved).unwrap();
        let pet = cfg.named_spawns("pond_turtle").next().unwrap();
        assert_eq!(pet.individual.activity, 0.);
        assert_eq!(pet.name.as_deref(), Some("Kai"));
        assert_eq!(
            cfg.pets.pond_turtle[0].skin_color.as_deref(),
            Some("original")
        );
        let change = f.take().unwrap();
        assert!(change.profiles.contains_key(&("pond_turtle", "a".into())));
    }

    #[test]
    fn lost_response_and_reopening_do_not_reapply_a_completed_save() {
        let f = Fixture::new(super::super::DEFAULT_TOML);
        let base = fs::read_to_string(&f.0).unwrap();
        let draft = base.replace("sprite_size       = 150", "sprite_size       = 300");
        let (tx, rx) = std::sync::mpsc::channel();
        drop(rx);
        let saved = commit(&f.0, &base, &draft, &f.1, Some(tx)).unwrap();
        let change = f.take().unwrap();
        assert_eq!(change.size, Some(300));
        assert!(change.feedback.unwrap().send(false).is_err());
        assert_eq!(f.save(&base, &draft).unwrap(), saved);
        assert!(f.take().is_none());
        assert_eq!(f.save(&saved, &saved).unwrap(), saved);
        assert!(f.take().is_none());
    }

    #[test]
    fn mixed_save_preserves_origin_comments_and_unrelated_fields() {
        let base = "[vivarium]\ndisplay_scale = 0.5 # custom\n";
        let f = Fixture::new(&format!("{base}origin_x=77.0\nfuture=true\n"));
        let draft = "[vivarium]\ndisplay_scale=1.0\nenabled=true\n[display]\nsprite_size=300\n[characters]\npond_turtle=3\n[speech]\nenabled=false\n";
        let saved = f.save(base, draft).unwrap();
        assert!(
            saved.contains("origin_x=77.0")
                && saved.contains("future=true")
                && saved.contains("# custom")
        );
        assert_eq!(validate(&saved).unwrap().characters.pond_turtle, 3);
        let diff = f.take().unwrap();
        assert_eq!(diff.zoom, Some(1.));
        assert_eq!(diff.size, Some(300));
        assert!(!diff.speech.unwrap().enabled);
        assert!(diff.profiles.is_empty());
        assert_eq!(f.save(base, draft).unwrap(), saved);
        assert!(f.take().is_none());
    }

    #[test]
    fn stale_invalid_or_missing_document_never_commits() {
        let base = "[display]\nsprite_size=80\n";
        let f = Fixture::new(base);
        assert_eq!(
            f.save("", "[display]\nsprite_size=150"),
            Err(Error::Conflict)
        );
        for bad in [
            "[",
            "[display]\nsprite_size=301",
            "[display]\ntick_rate_ac=45",
            "[speech]\nspeech_lock_sec=nan",
            "[characters]\nbearded_dragon=0\npond_turtle=0\nleopard_gecko=0",
            "[[pets.pond_turtle]]\nactivity_offset=21",
        ] {
            assert_eq!(f.save(base, bad), Err(Error::Invalid));
        }
        assert_eq!(fs::read_to_string(&f.0).unwrap(), base);
        fs::write(&f.0, "[").unwrap();
        assert_eq!(f.save(base, base), Err(Error::Invalid));
        fs::remove_file(&f.0).unwrap();
        assert_eq!(f.save(base, base), Err(Error::Read));
        assert!(f.take().is_none());
    }

    #[test]
    fn an_undo_supersedes_only_its_own_pending_target() {
        let f = Fixture::new("");
        let intermediate = f
            .save("", "[display]\nsprite_size=300\nfont_size=18")
            .unwrap();
        f.save(&intermediate, &intermediate.replace("300", "150"))
            .unwrap();
        let diff = f.take().unwrap();
        assert_eq!(diff.size, Some(150));
        assert_eq!(diff.font_size, Some(18));
    }

    #[test]
    fn migrate_once_and_combine_distinct_fields_by_identity() {
        let f = Fixture::new("[[pets.pond_turtle]]\nname='Sam'\n");
        let base = fs::read_to_string(&f.0).unwrap();
        let saved = f.save(&base, &format!("schema_version=1\n{base}")).unwrap();
        assert!(saved.contains("legacy-0") && saved.contains("activity_offset"));
        let other = saved.replace("Sam", "Kai");
        fs::write(&f.0, other).unwrap();
        let ours = format!("{saved}\nfuture='ok'\n");
        let merged = f.save(&saved, &ours).unwrap();
        assert!(merged.contains("Kai") && merged.contains("future"));
        assert_eq!(
            f.save(&saved, &saved.replace("Sam", "Ren")),
            Err(Error::Conflict)
        );
    }
}
