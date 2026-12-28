use super::*;
use crate::device_sync::{format::Revision, profile_traits, reconcile::Request};
use crate::pet_traits::{FIELDS, initial_offsets};

pub(super) fn pets(root: &Path) -> Vec<toml::Value> {
    let text = fs::read_to_string(root.join("user.toml")).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    doc["pets"]["pond_turtle"].as_array().unwrap().clone()
}

pub(super) fn axes(row: &toml::Value) -> [i8; 4] {
    FIELDS.map(|field| row[field].as_integer().unwrap().try_into().unwrap())
}

pub(super) fn edit(root: &Path, index: usize, offsets: [i8; 4]) {
    let path = root.join("user.toml");
    let mut doc: toml_edit::DocumentMut = fs::read_to_string(&path).unwrap().parse().unwrap();
    for (k, v) in FIELDS.into_iter().zip(offsets) {
        doc["pets"]["pond_turtle"][index][k] = toml_edit::value(i64::from(v));
    }
    fs::write(path, doc.to_string()).unwrap();
}

fn append(folder: &Path, key: &str, parents: BTreeSet<Uuid>, value: Value) -> Uuid {
    let lib = exchange::marker(folder).unwrap().unwrap();
    let r = Revision::new(lib, key, parents, Some(value));
    let file = folder.join("revisions").join(format!("{}.json", r.id));
    exchange::save(&file, &r).unwrap();
    r.id
}

fn refresh(root: &Path, folder: &Path) -> Value {
    run(&mut Engine::default(), root, folder, json!({})).view["pending"].clone()
}

#[test]
fn legacy_pair_converges_without_republishing_and_inherits_saved_axes() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [a, b, folder] = ["a", "b", "exchange"].map(|s| dir.join(s));
    fixture(&a, 1);
    fixture(&b, 1);
    fs::create_dir(&folder).unwrap();
    let lib = Uuid::new_v4();
    exchange::create(&folder, lib).unwrap();
    let shared = Uuid::new_v4().to_string();
    let key = format!("pond_turtle/{shared}");
    let legacy = append(&folder, &key, BTreeSet::new(), json!({"name":"Kai"}));
    for root in [&a, &b] {
        connect(&mut Engine::default(), root, &folder);
        let rows = pets(root);
        assert_eq!(axes(&rows[0]), initial_offsets("pond_turtle", &shared));
    }
    let id_a = pets(&a)[0]["id"].clone();
    let id_b = pets(&b)[0]["id"].clone();
    assert_ne!(id_a, id_b);
    let history = || exchange::history(&folder, lib).unwrap();
    let before = history().revisions.len();
    for root in [&b, &a] {
        let saved = fs::read(root.join("user.toml")).unwrap();
        assert_eq!(refresh(root, &folder), json!([]));
        assert_eq!(fs::read(root.join("user.toml")).unwrap(), saved);
    }
    assert_eq!(history().revisions.len(), before);
    assert_eq!(history().heads().unwrap()[&key], [legacy].into());

    edit(&a, 0, [20, -17, 0, 6]);
    assert_eq!(refresh(&a, &folder), json!([]));
    let manual = *history().heads().unwrap()[&key].first().unwrap();
    // Two older saves omit all or some adjustments. An explicit zero replaces 20.
    let renamed = append(&folder, &key, [manual].into(), json!({"name":"New"}));
    let tinted = append(
        &folder,
        &key,
        [renamed].into(),
        json!({"name":"New","skin_color":"gold_brown","activity_offset":0}),
    );
    for (root, id) in [(&a, id_a), (&b, id_b)] {
        assert_eq!(refresh(root, &folder), json!([]));
        let rows = pets(root);
        assert_eq!(rows[0]["id"], id);
        assert_eq!(rows[0]["name"].as_str(), Some("New"));
        assert_eq!(rows[0]["skin_color"].as_str(), Some("gold_brown"));
        assert_eq!(axes(&rows[0]), [0, -17, 0, 6]);
        let bindings =
            super::super::profile_bindings(root, &folder.canonicalize().unwrap()).unwrap();
        assert_eq!(
            bindings.defaults("pond_turtle", id.as_str().unwrap()),
            [0, -17, 0, 6]
        );
        assert_eq!(refresh(root, &folder), json!([]));
    }
    assert_eq!(history().heads().unwrap()[&key], [tinted].into());
    assert_eq!(history().revisions.len(), before + 3);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn simultaneous_edits_preserve_the_local_pet_and_allow_a_copy_after_settings_closes() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [a, b, left, right] = ["a", "b", "left", "right"].map(|s| dir.join(s));
    for (root, folder) in [(&a, &left), (&b, &right)] {
        fixture(root, 1);
        fs::create_dir(folder).unwrap();
    }
    fs::write(a.join("user.toml"), "[pets]\npond_turtle=[{name='Kai',id='local',hue=150,activity_offset=17.0,secret='local only'},{name=' ',id='blank'}]\n").unwrap();
    connect(&mut Engine::default(), &a, &left);
    transfer(&left, &right);
    connect(&mut Engine::default(), &b, &right);
    let saved = pets(&b);
    assert_eq!(saved.len(), 1);
    assert_eq!(axes(&saved[0])[0], 17);
    assert!(saved[0].get("secret").is_none());
    let local_id = saved[0]["id"].clone();
    let active = toml::from_str::<crate::user_config::UserConfig>(
        &fs::read_to_string(b.join("user.toml")).unwrap(),
    )
    .unwrap()
    .next_spawn("pond_turtle", &[]);
    edit(&a, 0, [0; 4]);
    edit(&b, 0, [-20, 4, 8, 13]);
    assert_eq!(refresh(&a, &left), json!([]));
    assert_eq!(refresh(&b, &right), json!([]));
    transfer(&left, &right);
    let pending = refresh(&b, &right);
    assert_eq!(pending.as_array().unwrap().len(), 1);
    let row = &pending[0];
    assert_eq!(row["kind"], "conflict");
    let choice = row["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["value"]["activity_offset"] == 0)
        .unwrap();
    let mut resolve: Request = serde_json::from_value(json!({
        "action":"resolve","choice":choice["id"],"key":row["key"],"heads":row["heads"],"copies":true
    }))
    .unwrap();
    let before = fs::read(b.join("user.toml")).unwrap();
    resolve.settings_open = true;
    let outcome = run_request(&mut Engine::default(), &b, &right, &resolve);
    assert_eq!(outcome.view["pending"][0]["editing"], true);
    assert_eq!(fs::read(b.join("user.toml")).unwrap(), before);
    resolve.settings_open = false;
    let outcome = run_request(&mut Engine::default(), &b, &right, &resolve);
    assert_eq!(outcome.view["pending"], json!([]));
    assert_eq!(outcome.active, None);
    let rows = pets(&b);
    assert_eq!(rows[0]["id"], local_id);
    assert_eq!(axes(&rows[0]), [0; 4]);
    assert_eq!(axes(&rows[1]), [-20, 4, 8, 13]);
    assert_ne!(rows[1]["id"], local_id);
    assert_eq!(active.individual.activity, 0.17);
    transfer(&right, &left);
    assert_eq!(refresh(&a, &left), json!([]));
    let rows = pets(&a);
    assert_eq!(rows[0]["id"].as_str(), Some("local"));
    assert_eq!(axes(&rows[0]), [0; 4]);
    assert_eq!(rows[1]["id"].as_str(), Some("blank"));
    assert!(rows[1].get("activity_offset").is_none());
    assert_eq!(axes(&rows[2]), [-20, 4, 8, 13]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_or_future_values_wait_for_a_supported_revision_without_blocking_cages() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [root, folder] = ["a", "exchange"].map(|s| dir.join(s));
    fixture(&root, 1);
    fs::create_dir(&folder).unwrap();
    fs::write(
        root.join("user.toml"),
        "[pets]\npond_turtle=[{name='Kai',id='a'}]\n",
    )
    .unwrap();
    connect(&mut Engine::default(), &root, &folder);
    let lib = exchange::marker(&folder).unwrap().unwrap();
    let history = exchange::history(&folder, lib).unwrap();
    let pet = history
        .revisions
        .values()
        .find(|r| r.object.starts_with("pond_turtle/"))
        .unwrap();
    let cage = history
        .revisions
        .values()
        .find(|r| r.object.starts_with("cage/") && r.value.as_ref().unwrap()["habitat"] == "pond")
        .unwrap();
    let mut changed = cage.value.clone().unwrap();
    changed["layout"]["water"]["depth_px"] = json!(83);
    append(&folder, &cage.object, [cage.id].into(), changed);
    let before = fs::read(root.join("user.toml")).unwrap();
    let mut parent = pet.id;
    for bad in [
        json!({"activity_offset":21}),
        json!({"curiosity_offset":-21}),
        json!({"boldness_offset":0.5}),
        json!({"agility_offset":"3"}),
        json!({"future":true}),
    ] {
        let mut value = bad;
        value["name"] = json!("Incoming");
        parent = append(&folder, &pet.object, [parent].into(), value);
        let pending = refresh(&root, &folder);
        assert_eq!(pending[0]["kind"], "unsupported");
        assert_eq!(fs::read(root.join("user.toml")).unwrap(), before);
    }
    assert!(
        fs::read_to_string(root.join("vivarium/cages/2.toml"))
            .unwrap()
            .contains("depth_px = 83")
    );
    let mut repaired = pet.value.clone().unwrap();
    repaired["name"] = json!("Recovered");
    append(&folder, &pet.object, [parent].into(), repaired.clone());
    assert_eq!(refresh(&root, &folder), json!([]));
    assert_eq!(
        axes(&pets(&root)[0]),
        profile_traits::offsets(&repaired).unwrap()
    );
    assert_eq!(pets(&root)[0]["name"].as_str(), Some("Recovered"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn choosing_a_legacy_rename_keeps_the_concurrent_personality_edit() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [root, folder] = ["data", "exchange"].map(|s| dir.join(s));
    fixture(&root, 1);
    fs::create_dir(&folder).unwrap();
    let lib = Uuid::new_v4();
    exchange::create(&folder, lib).unwrap();
    let key = format!("pond_turtle/{}", Uuid::new_v4());
    let start = append(&folder, &key, BTreeSet::new(), json!({"name":"Kai"}));
    connect(&mut Engine::default(), &root, &folder);
    let saved = [20, -19, 0, 17];
    edit(&root, 0, saved);
    assert_eq!(refresh(&root, &folder), json!([]));
    let old = append(
        &folder,
        &key,
        [start].into(),
        json!({"name":"Kai II","shell_color":"chestnut"}),
    );
    let pending = refresh(&root, &folder);
    let row = &pending[0];
    assert_eq!(row["kind"], "conflict");
    let old_choice = row["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == json!(old))
        .unwrap();
    assert_eq!(profile_traits::offsets(&old_choice["value"]), Some(saved));
    let result = run(
        &mut Engine::default(),
        &root,
        &folder,
        json!({"action":"resolve", "key": key, "heads":row["heads"], "choice":old}),
    );
    assert_eq!(result.view["pending"], json!([]));
    let rows = pets(&root);
    assert_eq!(axes(&rows[0]), saved);
    assert_eq!(rows[0]["name"].as_str(), Some("Kai II"));
    assert_eq!(rows[0]["shell_color"].as_str(), Some("chestnut"));
    assert_eq!(refresh(&root, &folder), json!([]));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn first_match_preserves_the_only_saved_value_and_reports_two_different_values() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [a, b, folder] = ["a", "b", "exchange"].map(|s| dir.join(s));
    for root in [&a, &b] {
        fixture(root, 1);
        fs::write(
            root.join("user.toml"),
            "[pets]\npond_turtle=[{id='local',name='Kai'}]\n",
        )
        .unwrap();
    }
    fs::create_dir(&folder).unwrap();
    let lib = Uuid::new_v4();
    exchange::create(&folder, lib).unwrap();
    let key = format!("pond_turtle/{}", Uuid::new_v4());
    append(&folder, &key, BTreeSet::new(), json!({"name":"Kai"}));
    let pair = |root: &Path| {
        let mut engine = Engine::default();
        let preview = run(&mut engine, root, &folder, json!({})).view;
        let from = preview["local"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "Kai")
            .unwrap()["key"]
            .as_str()
            .unwrap();
        run(
            &mut engine,
            root,
            &folder,
            json!({"action":"connect","token":preview["token"],"matches":{(from):key}}),
        )
        .view
    };
    let saved = [-19, 14, 16, -20];
    edit(&a, 0, saved);
    assert_eq!(pair(&a)["pending"], json!([]));
    assert_eq!(axes(&pets(&a)[0]), saved);
    let history = exchange::history(&folder, lib).unwrap();
    let current = *history.heads().unwrap()[&key].first().unwrap();
    assert_eq!(
        profile_traits::offsets(history.revisions[&current].value.as_ref().unwrap()),
        Some(saved)
    );
    edit(&b, 0, [0; 4]);
    let result = pair(&b);
    assert_eq!(result["pending"][0]["kind"], "conflict");
    let choices = result["pending"][0]["versions"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    for expected in [saved, [0; 4]] {
        assert!(
            choices
                .iter()
                .any(|x| profile_traits::offsets(&x["value"]) == Some(expected))
        );
    }
    assert_eq!(axes(&pets(&b)[0]), [0; 4]);
    assert_eq!(pets(&b)[0]["id"].as_str(), Some("local"));
    fs::remove_dir_all(dir).unwrap();
}
