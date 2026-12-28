use super::*;
use crate::vivarium::personality::Traits;
use std::fs;
use uuid::Uuid;

fn migrate(path: &Path) -> UserConfig {
    let text = fs::read_to_string(path).unwrap();
    let mut cfg: UserConfig = toml::from_str(&text).unwrap();
    migrate_profiles(&mut cfg, path, &text).unwrap();
    cfg
}

#[test]
fn migration_is_retryable_and_keeps_valid_fields_including_zeros() {
    let path = std::env::temp_dir().join(format!("{}.toml", Uuid::new_v4()));
    let text = r#"# Retain this comment
[pets]
pond_turtle = [{name="Kai", curiosity_offset=0, activity_offset=20, agility_offset=-20.0, other=7}]
leopard_gecko = [{id="empty", name=" "}]
[[pets.bearded_dragon]]
id = "first"
name = "A"
activity_offset = 0
curiosity_offset = 0
boldness_offset = 0
agility_offset = 0
[[pets.bearded_dragon]]
id = "second"
name = "B"
activity_offset = -21
curiosity_offset = 0.5
boldness_offset = "bad"
agility_offset = 16
"#;
    let mut interrupted: UserConfig = toml::from_str(text).unwrap();
    let newer = format!("{text}# Edited by Settings\n");
    fs::write(&path, &newer).unwrap();
    assert!(migrate_profiles(&mut interrupted, &path, text).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    let cfg = migrate(&path);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.starts_with("# Retain this comment"));
    assert!(saved.contains("# Edited by Settings"));
    assert_eq!(
        saved.parse::<toml::Table>().unwrap()["pets"]["pond_turtle"][0]["other"].as_integer(),
        Some(7)
    );
    let kai = &cfg.pets.pond_turtle[0];
    assert_eq!(kai.id, "legacy-0");
    assert_eq!(kai.offsets, interrupted.pets.pond_turtle[0].offsets);
    let t = kai.offsets.traits();
    assert_eq!((t.activity, t.curiosity, t.agility), (0.2, 0., -0.2));
    assert!(kai.offsets.complete() && t.boldness.abs() <= 0.15);
    assert_eq!(cfg.pets.leopard_gecko[0].offsets, Default::default());
    let first = cfg.pets.bearded_dragon[0].offsets;
    assert!(first.complete());
    assert_eq!(first.traits(), Traits::default());
    let second = cfg.pets.bearded_dragon[1].offsets;
    assert!(second.complete());
    let t = second.traits();
    assert_eq!(t.agility, 0.16);
    assert!(t.activity.abs() <= 0.15 && t.curiosity.abs() <= 0.15 && t.boldness.abs() <= 0.15);
    let again = migrate(&path);
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    assert_eq!(again.pets.pond_turtle[0].offsets, kai.offsets);
    assert_eq!(again.pets.bearded_dragon[1].offsets, second);
    fs::remove_file(path).unwrap();
}

#[test]
fn offsets_follow_profile_identity_through_edits_removal_and_relaunch() {
    let path = std::env::temp_dir().join(format!("{}.toml", Uuid::new_v4()));
    let species = "bearded_dragon";
    fs::write(
        &path,
        r#"
[characters]
bearded_dragon=2
[pets]
bearded_dragon=[{id="first", name="Kai"}, {id="second", name="Kai"}]
pond_turtle=[{id="first", name="Kai"}]
"#,
    )
    .unwrap();
    let cfg = migrate(&path);
    let pets = cfg.startup_spawns();
    let (a, b) = (pets[0].individual, pets[1].individual);
    assert_ne!(a, b);
    assert_ne!(a, pets[2].individual);
    assert_eq!(cfg.next_spawn(species, &["second"]).individual, a);
    assert_eq!(cfg.next_spawn(species, &["first"]).individual, b);
    assert!(
        cfg.next_spawn(species, &["first", "second"])
            .profile_id
            .is_none()
    );

    let mut doc = fs::read_to_string(&path)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    let rows = doc["pets"][species].as_array_mut().unwrap();
    let mut first = rows.remove(0);
    let row = first.as_inline_table_mut().unwrap();
    row.insert("name", "Renamed".into());
    row.insert("body_color", "straw".into());
    rows.push(first);
    fs::write(&path, doc.to_string()).unwrap();
    let after = migrate(&path).startup_spawns();
    assert_eq!(after[0].individual, b);
    assert_eq!(after[1].name.as_deref(), Some("Renamed"));
    assert_eq!(after[1].individual, a);

    doc["pets"][species].as_array_mut().unwrap().remove(1);
    fs::write(&path, doc.to_string()).unwrap();
    let after = migrate(&path);
    assert_eq!(after.pets.bearded_dragon.len(), 1);
    assert_eq!(after.next_spawn(species, &[]).individual, b);
    assert!(after.next_spawn(species, &["second"]).profile_id.is_none());
    fs::remove_file(path).unwrap();
}

#[test]
fn paired_profiles_use_the_cached_shared_identity_while_offline() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let library = Uuid::new_v4();
    let dir = root.join("device-sync").join(library.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        root.join("device-sync/connections.json"),
        format!(r#"{{"offline":"{library}"}}"#),
    )
    .unwrap();
    let path = root.join("user.toml");
    let shared = Uuid::new_v4();
    let old = "[sync]\nenabled=true\nfolder='offline'\n[pets]\npond_turtle=[{id='local-mac', name='Kai'}]";
    fs::write(&path, old).unwrap();
    let pending = dir.join("pending.json");
    fs::write(&pending, "{}").unwrap();
    let mut cfg: UserConfig = toml::from_str(old).unwrap();
    assert!(migrate_profiles(&mut cfg, &path, old).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    fs::remove_file(pending).unwrap();

    let load = |local: &str| {
        let key = format!("pond_turtle/{shared}");
        let state = serde_json::json!({
            "bindings": { (key): local, "bearded_dragon/another": local },
            "base": {}, "seen": {}, "last": 0
        });
        fs::write(dir.join("state.json"), state.to_string()).unwrap();
        fs::write(&path, format!("[sync]\nenabled=true\nfolder='offline'\n[pets]\npond_turtle=[{{id='{local}', name='Kai'}}]")).unwrap();
        migrate(&path).next_spawn("pond_turtle", &[]).individual
    };
    let a = load("local-mac");
    assert_eq!(a, load("local-windows"));
    assert_eq!(a, load(&shared.to_string()));

    // The last synced values take priority over generated ones, even offline.
    let key = format!("pond_turtle/{shared}");
    let state = serde_json::json!({
        "bindings": { (key.clone()): "local-mac" },
        "offsets": { (key): [20, -18, 0, 11] },
        "base": {}, "seen": {}, "last": 0
    });
    fs::write(dir.join("state.json"), state.to_string()).unwrap();
    fs::write(
        &path,
        old.replace("name='Kai'", "name='Kai', agility_offset=0"),
    )
    .unwrap();
    let cached = migrate(&path).next_spawn("pond_turtle", &[]).individual;
    assert_eq!(
        cached,
        Traits {
            activity: 0.20,
            curiosity: -0.18,
            boldness: 0.,
            agility: 0.
        }
    );
    fs::remove_dir_all(root).unwrap();
}
