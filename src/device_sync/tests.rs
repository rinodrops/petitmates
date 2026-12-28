use super::{
    exchange,
    reconcile::{Engine, Outcome},
};
use crate::vivarium::{
    self, BackConfig,
    habitat::{Habitat, logical_width},
    library::{Cage, Library},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};
use uuid::Uuid;

mod traits;

pub(super) fn fixture(root: &Path, active: u64) {
    let dir = root.join("vivarium/cages");
    fs::create_dir_all(&dir).unwrap();
    let mut lib = Library {
        active,
        cages: vec![],
    };
    for (id, h, w, n) in [
        (1, Habitat::Dry, 90, "Sand and driftwood"),
        (2, Habitat::Pond, 120, "Pond and basking bank"),
        (3, Habitat::Shelters, 60, "Skulls and cork"),
    ] {
        lib.cages.push(Cage {
            id,
            habitat: h,
            name: n.into(),
            width: logical_width(w),
            height: logical_width(45),
            back: BackConfig::default(),
        });
        fs::write(dir.join(format!("{id}.toml")), h.builtin()).unwrap();
    }
    fs::write(dir.join("library.json"), serde_json::to_vec(&lib).unwrap()).unwrap();
    fs::write(
        root.join("user.toml"),
        format!("[display]\nscale={active}\n"),
    )
    .unwrap();
    fs::write(root.join("startup-pets.json"), format!("local-{active}")).unwrap();
}
fn run(e: &mut Engine, root: &Path, folder: &Path, req: Value) -> Outcome {
    let req = serde_json::from_value(req).unwrap();
    run_request(e, root, folder, &req)
}

fn run_request(
    e: &mut Engine,
    root: &Path,
    folder: &Path,
    req: &super::reconcile::Request,
) -> Outcome {
    let mut ids = BTreeSet::new();
    for h in [Habitat::Dry, Habitat::Pond, Habitat::Shelters] {
        let cfg: vivarium::AssemblyConfig = toml::from_str(h.builtin()).unwrap();
        ids.extend(cfg.substrate);
        ids.extend(cfg.instances.into_iter().map(|i| i.part));
    }
    e.run(root, folder, req, &ids, false, |_| Ok(())).unwrap()
}
fn connect(e: &mut Engine, root: &Path, folder: &Path) {
    let preview = run(e, root, folder, json!({})).view;
    assert_eq!(preview["mode"], "preview");
    let view = run(
        e,
        root,
        folder,
        json!({"action":"connect","token":preview["token"]}),
    )
    .view;
    assert_eq!(view["mode"], "connected");
}
fn transfer(a: &Path, b: &Path) {
    fs::copy(a.join(exchange::MARKER), b.join(exchange::MARKER)).unwrap();
    fs::create_dir_all(b.join("revisions")).unwrap();
    for p in fs::read_dir(a.join("revisions")).unwrap() {
        let p = p.unwrap();
        fs::copy(p.path(), b.join("revisions").join(p.file_name())).unwrap();
    }
}
#[test]
fn white_sand_survives_profile_transfer_and_restart() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [mac, win, a, b] = ["mac", "win", "a", "b"].map(|s| dir.join(s));
    for (root, folder, id) in [(&mac, &a, 1), (&win, &b, 3)] {
        fixture(root, id);
        fs::create_dir(folder).unwrap();
    }
    fs::write(
        mac.join("user.toml"),
        "[pets]\nbearded_dragon=[{id='first',name='Sora',body_color='white_sand'}]\n",
    ).unwrap();
    fs::write(win.join("user.toml"), "[characters]\nbearded_dragon=1\n").unwrap();
    connect(&mut Engine::default(), &mac, &a);
    transfer(&a, &b);
    connect(&mut Engine::default(), &win, &b);
    let text = fs::read_to_string(win.join("user.toml")).unwrap();
    let config: crate::user_config::UserConfig = toml::from_str(&text).unwrap();
    let pet = config.startup_spawns().into_iter().find(|p| p.species == "bearded_dragon").unwrap();
    assert_eq!(pet.name.as_deref(), Some("Sora"));
    assert!(matches!(pet.coat, Some(crate::coat::Coat::WhiteSand)));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn separate_folders_converge_and_conflicts_preserve_both_edits() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [mac, win, a, b] = ["mac", "win", "a", "b"].map(|s| dir.join(s));
    for (r, f, id) in [(&mac, &a, 1), (&win, &b, 3)] {
        fixture(r, id);
        fs::create_dir(f).unwrap();
    }
    let mut e = Engine::default();
    let mut w = Engine::default();
    let p = mac.join("user.toml");
    fs::write(&p,"[pets]\npond_turtle=[{id='a',name='Kai',shell_color='green',skin_color='gold_brown'},{id='b',name='Kai'}]\n").unwrap();
    connect(&mut e, &mac, &a);
    transfer(&a, &b);
    connect(&mut w, &win, &b);
    let p = win.join("user.toml");
    let text = fs::read_to_string(&p).unwrap();
    assert_eq!(text.matches("Kai").count(), 2);
    fs::write(&p, text.replace("green", "amber")).unwrap();
    let cagefile = Path::new("vivarium/cages/2.toml");
    fs::write(
        mac.join(cagefile),
        Habitat::Pond
            .builtin()
            .replace("depth_px = 98", "depth_px = 85"),
    )
    .unwrap();
    run(&mut e, &mac, &a, json!({}));
    run(&mut w, &win, &b, json!({}));
    transfer(&a, &b);
    transfer(&b, &a);
    run(&mut e, &mac, &a, json!({}));
    let v = run(&mut w, &win, &b, json!({})).view;
    assert_eq!(v["pending"], json!([]));
    assert!(
        fs::read_to_string(mac.join("user.toml"))
            .unwrap()
            .contains("amber")
    );
    let received = fs::read_to_string(win.join(cagefile)).unwrap();
    assert!(received.contains("85.0"));
    assert_eq!(
        fs::read_to_string(win.join("startup-pets.json")).unwrap(),
        "local-3"
    );
    for (r, f, engine, depth) in [(&win, &b, &mut w, 70), (&mac, &a, &mut e, 60)] {
        fs::write(
            r.join(cagefile),
            Habitat::Pond
                .builtin()
                .replace("depth_px = 98", &format!("depth_px = {depth}")),
        )
        .unwrap();
        run(engine, r, f, json!({}));
    }
    transfer(&a, &b);
    let v = run(&mut w, &win, &b, json!({})).view;
    let c = &v["pending"][0];
    assert_eq!(c["kind"], "conflict");
    run(
        &mut w,
        &win,
        &b,
        json!({"action":"resolve","key":c["key"],"heads":c["heads"],"choice":c["versions"][0]["id"],"copies":true}),
    );
    run(&mut w, &win, &b, json!({}));
    transfer(&b, &a);
    run(&mut e, &mac, &a, json!({}));
    let lib: Library =
        serde_json::from_slice(&fs::read(mac.join("vivarium/cages/library.json")).unwrap())
            .unwrap();
    assert_eq!(lib.active, 1);
    assert_eq!(lib.cages.len(), 4);
    let count = fs::read_dir(a.join("revisions")).unwrap().count();
    run(&mut Engine::default(), &mac, &a, json!({}));
    assert_eq!(fs::read_dir(a.join("revisions")).unwrap().count(), count);
    fs::remove_dir_all(dir).unwrap();
}

// Run on each native OS against independent app-data and exchange directories.
// Transfer only the exchange directory between the three invocations.
#[test]
#[ignore = "requires two native hosts and an externally transferred exchange folder"]
fn native_round_trip() {
    use crate::behavior::Dir;
    use crate::vivarium::habitat::Resident;
    use rand::SeedableRng;
    let root = std::path::PathBuf::from(std::env::var_os("PM_TEST_DATA").unwrap());
    let folder = std::path::PathBuf::from(std::env::var_os("PM_TEST_EXCHANGE").unwrap());
    let stage = std::env::var("PM_TEST_STAGE").unwrap();
    let file = root.join("vivarium/cages/2.toml");
    let user = root.join("user.toml");
    let mut e = Engine::default();
    match stage.as_str() {
        "send" => {
            assert!(!root.exists());
            fixture(&root, 1);
            fs::create_dir_all(&folder).unwrap();
            fs::write(
                &file,
                format!(
                    "background = \"hubei_pond\"\n{}",
                    Habitat::Pond
                        .builtin()
                        .replace("depth_px = 98", "depth_px = 92")
                ),
            )
            .unwrap();
            fs::write(&user,"[characters]\npond_turtle=2\n[pets]\npond_turtle=[{id='local-a',name='Sora',shell_color='olive_brown',skin_color='gold_brown'},{id='local-b',name='Sora',shell_color='olive_brown'}]\n").unwrap();
            let generated = crate::pet_traits::initial_offsets("pond_turtle", "local-a");
            traits::edit(&root, 0, generated);
            traits::edit(&root, 1, [20, -20, 4, -5]);
            connect(&mut e, &root, &folder);
        }
        "receive" => {
            assert!(!root.exists());
            fixture(&root, 2);
            connect(&mut e, &root, &folder);
            let v = run(&mut e, &root, &folder, json!({})).view;
            let pending = v["pending"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["kind"] == "active")
                .unwrap();
            assert!(fs::read_to_string(&file).unwrap().contains("depth_px = 98"));
            assert_eq!(
                run(
                    &mut e,
                    &root,
                    &folder,
                    json!({"action":"apply","key":pending["key"],"heads":pending["heads"]})
                )
                .active,
                Some(2)
            );
            let cfg: vivarium::AssemblyConfig =
                toml::from_str(&fs::read_to_string(file).unwrap()).unwrap();
            assert_eq!(cfg.background.as_deref(), Some("hubei_pond"));
            assert_eq!(cfg.water.depth_px, 92.0);
            assert!(
                cfg.instances
                    .iter()
                    .any(|i| i.part == "shore_ramp" && i.flip_x)
            );
            let cage = vivarium::resolve_layout(
                vivarium::inner_rect(logical_width(120), logical_width(45)),
                &cfg,
                &vivarium::load_part_catalog(),
            );
            for species in ["pond_turtle", "bearded_dragon"] {
                let (mut x, mut y) = vivarium::habitat::foothold(&cage, species, 650.).unwrap();
                let mut rng = rand::rngs::StdRng::seed_from_u64(123);
                let mut facing = Dir::Left;
                let mut r = Resident::default();
                let (mut max_depth, mut dry, mut climbed, mut min_x, mut max_x) =
                    (0f64, false, false, x, x);
                for _ in 0..12000 {
                    r.tick(
                        species,
                        &cage,
                        &mut x,
                        &mut y,
                        &mut facing,
                        0.05,
                        true,
                        &mut rng,
                    );
                    let depth = cage.depth_at(x, y);
                    max_depth = max_depth.max(depth);
                    dry |= depth < 1.0;
                    climbed |= depth < 1.0
                        && cage
                            .turtle_landings
                            .iter()
                            .any(|spot| (x - spot).abs() < 2.);
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
                println!(
                    "{species}: x={min_x:.1}..{max_x:.1}, max depth={max_depth:.1}, reached landing={climbed}"
                );
                assert!(max_x - min_x > 10.0 && dry);
                if species == "pond_turtle" {
                    assert!(max_depth > 20.0 && climbed)
                } else {
                    assert!(max_depth <= 1.0)
                }
            }
            let text = fs::read_to_string(&user).unwrap();
            assert!(!text.contains("local-a"));
            assert_eq!(text.matches("Sora").count(), 2);
            let rows = traits::pets(&root);
            let generated = crate::pet_traits::initial_offsets("pond_turtle", "local-a");
            assert_eq!(traits::axes(&rows[0]), generated);
            assert_eq!(traits::axes(&rows[1]), [20, -20, 4, -5]);
            fs::write(&user, text.replacen("olive_brown", "chestnut", 1)).unwrap();
            traits::edit(&root, 0, [-17, 20, -3, 5]);
            traits::edit(&root, 1, [0; 4]);
            let mut doc: toml::Value = toml::from_str(&fs::read_to_string(&user).unwrap()).unwrap();
            doc["pets"]["pond_turtle"].as_array_mut().unwrap().swap(0, 1);
            fs::write(&user, toml::to_string(&doc).unwrap()).unwrap();
            let updated = run(&mut e, &root, &folder, json!({}));
            assert_eq!(updated.view["pending"], json!([]));
            let reordered = traits::pets(&root);
            assert_eq!(reordered[0]["id"], rows[1]["id"]);
            assert_eq!(reordered[1]["id"], rows[0]["id"]);
            assert_eq!(
                fs::read_to_string(root.join("startup-pets.json")).unwrap(),
                "local-2"
            );
        }
        "verify" => {
            let v = run(&mut e, &root, &folder, json!({})).view;
            assert_eq!(v["pending"], json!([]));
            let rows = traits::pets(&root);
            assert_eq!(traits::axes(&rows[0]), [0; 4]);
            assert_eq!(traits::axes(&rows[1]), [-17, 20, -3, 5]);
            let cfg: crate::user_config::UserConfig =
                toml::from_str(&fs::read_to_string(user).unwrap()).unwrap();
            let p = &cfg.pets.pond_turtle;
            assert_eq!(p.len(), 2);
            assert_eq!(p[0].id, "local-b");
            assert_eq!(p[1].id, "local-a");
            assert_eq!(p[1].shell_color.as_deref(), Some("chestnut"));
            assert_eq!(p[1].skin_color.as_deref(), Some("gold_brown"));
            assert_eq!(p[0].shell_color.as_deref(), Some("olive_brown"));
            assert_eq!(
                fs::read_to_string(root.join("startup-pets.json")).unwrap(),
                "local-1"
            );
        }
        _ => panic!("Unknown verification stage"),
    }
}

#[test]
fn interrupted_import_replays_without_duplicates_or_overwriting_later_edits() {
    use super::{exchange::Journal, format::Revision, local::Change};
    let temp = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let folder = temp.join("exchange");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(temp.join("vivarium/cages")).unwrap();
    let id = Uuid::new_v4();
    exchange::create(&folder, id).unwrap();
    let rev = Revision::new(id, "order/cages", Default::default(), Some(json!([])));
    let j = Journal {
        library: id,
        revisions: vec![rev.clone()],
        changes: vec![
            Change {
                path: "user.toml".into(),
                before: None,
                after: Some("first".into()),
            },
            Change {
                path: "vivarium/cages/2.toml".into(),
                before: Some("old".into()),
                after: Some("second".into()),
            },
        ],
        active: None,
    };
    let path = temp.join("journal.json");
    exchange::save(&path, &j).unwrap();
    // The revision and the first application write reached disk before interruption.
    fs::create_dir(folder.join("revisions")).unwrap();
    exchange::save(
        &folder.join("revisions").join(format!("{}.json", rev.id)),
        &rev,
    )
    .unwrap();
    fs::write(temp.join("user.toml"), "first").unwrap();
    fs::write(temp.join("vivarium/cages/2.toml"), "unrelated edit").unwrap();
    assert!(j.replay(&temp, &folder, &path).is_err());
    assert_eq!(
        fs::read_to_string(temp.join("vivarium/cages/2.toml")).unwrap(),
        "unrelated edit"
    );
    fs::write(temp.join("vivarium/cages/2.toml"), "old").unwrap();
    j.replay(&temp, &folder, &path).unwrap();
    assert_eq!(
        fs::read_to_string(temp.join("vivarium/cages/2.toml")).unwrap(),
        "second"
    );
    assert_eq!(exchange::history(&folder, id).unwrap().revisions.len(), 1);
    assert!(!path.exists());
    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn synced_beams_accept_old_layouts_and_reject_invalid_angles() {
    use super::cages::SavedCage;
    let layout: vivarium::AssemblyConfig = toml::from_str(Habitat::Pond.builtin()).unwrap();
    let mut ids: BTreeSet<_> = layout.instances.iter().map(|i| i.part.clone()).collect();
    ids.extend(layout.substrate.clone());
    let index = layout.instances.iter().position(|i| i.part == "basking_lamp").unwrap();
    let mut v = json!(SavedCage {
        name: None, habitat: Habitat::Pond, width: 1280, height: 480,
        back: BackConfig::default(), layout,
    });
    assert!(v["layout"]["instances"][index].get("beam_deg").is_none());
    assert!(v["layout"]["instances"][index].get("watts").is_none());
    assert_eq!(SavedCage::parse(&v, &ids).unwrap().layout.instances[index].watts, 50);
    let mut two = v.clone();
    let mut second = two["layout"]["instances"][index].clone();
    second["watts"] = json!(35);
    second["y"] = json!(80.);
    second["beam_deg"] = json!(68);
    two["layout"]["instances"].as_array_mut().unwrap().push(second.clone());
    let saved = SavedCage::parse(&two, &ids).unwrap();
    let lamp = saved.layout.instances.last().unwrap();
    assert_eq!((lamp.watts, lamp.y, lamp.beam_deg), (35, 80., 68));
    two["layout"]["instances"].as_array_mut().unwrap().push(second);
    assert!(SavedCage::parse(&two, &ids).is_err());
    for invalid in [101, 255] {
        let mut invalid_lamp = v.clone();
        invalid_lamp["layout"]["instances"][index]["watts"] = json!(invalid);
        assert!(SavedCage::parse(&invalid_lamp, &ids).is_err());
    }
    let parse = |v: &Value| SavedCage::parse(v, &ids).map(|c| c.layout.instances[index].beam_deg);
    assert_eq!(parse(&v).unwrap(), 50);
    for degrees in [10, 24, 68, 90] {
        v["layout"]["instances"][index]["beam_deg"] = json!(degrees);
        assert_eq!(parse(&v).unwrap(), degrees);
    }
    for invalid in [9, 91, 180] {
        v["layout"]["instances"][index]["beam_deg"] = json!(invalid);
        assert!(parse(&v).is_err());
    }
}

#[test]
fn unknown_assets_and_absent_revisions_preserve_saved_cages() {
    use super::{exchange, format::Revision, reconcile::Request};
    let temp = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let root = temp.join("data");
    let folder = temp.join("folder");
    fixture(&root, 1);
    fs::create_dir(&folder).unwrap();
    let mut engine = Engine::default();
    connect(&mut engine, &root, &folder);
    let id = exchange::marker(&folder).unwrap().unwrap();
    let graph = exchange::history(&folder, id).unwrap();
    let r = graph
        .revisions
        .values()
        .find(|r| r.object.starts_with("cage/") && r.value.as_ref().unwrap()["habitat"] == "pond")
        .unwrap();
    let mut v = r.value.clone().unwrap();
    v["layout"]["instances"][0]["part"] = json!("missing-artwork");
    let unknown = Revision::new(id, &r.object, [r.id].into(), Some(v));
    let path = folder
        .join("revisions")
        .join(format!("{}.json", unknown.id));
    exchange::save(&path, &unknown).unwrap();
    let before = fs::read(root.join("vivarium/cages/2.toml")).unwrap();
    let pending = run(&mut engine, &root, &folder, json!({})).view;
    assert!(
        pending["pending"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "unsupported")
    );
    fs::remove_file(&path).unwrap();
    let error = engine
        .run(
            &root,
            &folder,
            &Request::default(),
            &Default::default(),
            false,
            |_| Ok(()),
        )
        .err()
        .unwrap();
    assert!(error.to_string().contains("Waiting"));
    assert_eq!(
        fs::read(root.join("vivarium/cages/2.toml")).unwrap(),
        before
    );
    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn matching_an_existing_pet_keeps_its_id_and_edit_delete_is_explicit() {
    let t = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [a, b, f] = ["a", "b", "exchange"].map(|s| t.join(s));
    fixture(&a, 1);
    fixture(&b, 2);
    fs::create_dir(&f).unwrap();
    let user = Path::new("user.toml");
    for (r, id) in [(&a, "pet-on-a"), (&b, "pet-on-b")] {
        fs::write(
            r.join(user),
            format!("[pets]\npond_turtle=[{{id='{id}',name='Kai',shell_color='ochre'}}]\n"),
        )
        .unwrap();
    }
    let mut ea = Engine::default();
    let mut eb = Engine::default();
    connect(&mut ea, &a, &f);
    let preview = run(&mut eb, &b, &f, json!({})).view;
    let pet = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "Kai")
            .unwrap()["key"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let from = pet(&preview["local"]);
    let to = pet(&preview["remote"]);
    run(
        &mut eb,
        &b,
        &f,
        json!({"action":"connect","token":preview["token"],"matches":{(from):to}}),
    );
    assert!(
        fs::read_to_string(b.join(user))
            .unwrap()
            .contains("pet-on-b")
    );
    fs::write(a.join(user), "[pets]\npond_turtle=[]\n").unwrap();
    run(&mut ea, &a, &f, json!({}));
    let txt = fs::read_to_string(b.join(user))
        .unwrap()
        .replace("ochre", "chestnut");
    fs::write(b.join(user), txt).unwrap();
    let v = run(&mut eb, &b, &f, json!({})).view;
    let conflict = v["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == to)
        .unwrap();
    let deleted = conflict["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["value"].is_null())
        .unwrap();
    run(
        &mut eb,
        &b,
        &f,
        json!({"action":"resolve","key":to,"choice":deleted["id"],"heads":conflict["heads"]}),
    );
    run(&mut ea, &a, &f, json!({}));
    for r in [&a, &b] {
        assert!(!fs::read_to_string(r.join(user)).unwrap().contains("Kai"));
    }
    fs::remove_dir_all(t).unwrap();
}

#[test]
fn active_cage_waits_for_saved_edits_and_a_foothold_for_every_resident() {
    use super::{exchange, format::Revision};
    let t = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let (root, folder) = (t.join("data"), t.join("exchange"));
    fixture(&root, 2);
    fs::create_dir(&folder).unwrap();
    let mut engine = Engine::default();
    connect(&mut engine, &root, &folder);
    let parts = vivarium::load_part_catalog();
    let assets = parts.keys().cloned().collect();
    let lib = exchange::marker(&folder).unwrap().unwrap();
    let graph = exchange::history(&folder, lib).unwrap();
    let pond = graph
        .revisions
        .values()
        .find(|r| r.object.starts_with("cage/") && r.value.as_ref().unwrap()["habitat"] == "pond")
        .unwrap();
    let mut wet = pond.value.clone().unwrap();
    wet["layout"]["bank"] = Value::Null;
    wet["layout"]["instances"] = json!([]);
    wet["layout"]["water"]["span"] = json!([0., 1.]);
    wet["layout"]["water"]["depth_px"] = json!(240.);
    let r = Revision::new(lib, &pond.object, [pond.id].into(), Some(wet));
    exchange::save(&folder.join("revisions").join(format!("{}.json", r.id)), &r).unwrap();
    let path = root.join("vivarium/cages/2.toml");
    let before = fs::read(&path).unwrap();
    let view = run(&mut engine, &root, &folder, json!({})).view;
    let update = &view["pending"][0];
    let req = serde_json::from_value(
        json!({"action":"apply","key":update["key"],"heads":update["heads"]}),
    )
    .unwrap();
    for draft in [true, false] {
        let outcome = engine
            .run(&root, &folder, &req, &assets, false, |c| {
                if draft {
                    return Err(std::io::Error::other("Unsaved layout"));
                }
                let layout = vivarium::resolve_layout(
                    vivarium::inner_rect(c.width, c.height),
                    &c.layout,
                    &parts,
                );
                assert!(vivarium::habitat::foothold(&layout, "pond_turtle", 150.).is_some());
                vivarium::habitat::foothold(&layout, "bearded_dragon", 700.)
                    .map(|_| ())
                    .ok_or_else(|| std::io::Error::other("No dry foothold"))
            })
            .unwrap();
        assert!(outcome.active.is_none());
        assert_eq!(
            outcome.view["pending"][0]["reason"],
            if draft {
                "Unsaved layout"
            } else {
                "No dry foothold"
            }
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    let delete = Revision::new(lib, &r.object, [r.id].into(), None);
    exchange::save(
        &folder.join("revisions").join(format!("{}.json", delete.id)),
        &delete,
    )
    .unwrap();
    assert_eq!(
        run(&mut engine, &root, &folder, json!({})).view["pending"][0]["kind"],
        "switch"
    );
    let index = root.join("vivarium/cages/library.json");
    let mut local: Library = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    local.active = 1;
    fs::write(&index, serde_json::to_vec(&local).unwrap()).unwrap();
    run(&mut engine, &root, &folder, json!({}));
    assert!(!path.exists());
    fs::remove_dir_all(t).unwrap();
}

#[test]
fn syncing_with_settings_open_preserves_edits_and_receives_cages() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let [mac, win, a, b] = ["mac", "win", "a", "b"].map(|s| dir.join(s));
    for (root, exchange) in [(&mac, &a), (&win, &b)] {
        fixture(root, 1);
        fs::create_dir(exchange).unwrap();
    }
    let mut sender = Engine::default();
    let mut receiver = Engine::default();
    let source = mac.join("user.toml");
    fs::write(
        &source,
        "[vivarium]\ndisplay_scale = 1.25\norigin_x = 90.0\n[pets]\npond_turtle=[{id='a',name='Kai',shell_color='green'}]\n",
    )
    .unwrap();
    connect(&mut sender, &mac, &a);
    transfer(&a, &b);
    connect(&mut receiver, &win, &b);
    fs::write(
        &source,
        fs::read_to_string(&source)
            .unwrap()
            .replace("green", "amber"),
    )
    .unwrap();
    traits::edit(&mac, 0, [19, 0, -20, 11]);
    let cage = Path::new("vivarium/cages/2.toml");
    fs::write(
        mac.join(cage),
        Habitat::Pond
            .builtin()
            .replace("depth_px = 98", "depth_px = 75"),
    )
    .unwrap();
    run(&mut sender, &mac, &a, json!({}));
    transfer(&a, &b);

    let before = fs::read(win.join("user.toml")).unwrap();
    let refresh = super::reconcile::Request {
        action: "refresh".into(),
        settings_open: true,
        ..Default::default()
    };
    let outcome = run_request(&mut receiver, &win, &b, &refresh);
    assert!(
        outcome.view["pending"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "settings")
    );
    assert_eq!(fs::read(win.join("user.toml")).unwrap(), before);
    assert!(fs::read_to_string(win.join(cage)).unwrap().contains("75.0"));

    let saved = String::from_utf8(before)
        .unwrap()
        .replace("scale = 1", "scale = 2")
        .replace("scale=1", "scale=2");
    let saved = format!("{saved}\n[vivarium]\ndisplay_scale = 0.625\norigin_x = -200.0\n");
    fs::write(win.join("user.toml"), saved).unwrap();
    let outcome = run(&mut receiver, &win, &b, json!({}));
    assert_eq!(outcome.view["pending"], json!([]));
    let settings: toml::Value =
        toml::from_str(&fs::read_to_string(win.join("user.toml")).unwrap()).unwrap();
    assert_eq!(settings["display"]["scale"].as_integer(), Some(2));
    assert_eq!(settings["vivarium"]["display_scale"].as_float(), Some(0.625));
    assert_eq!(settings["vivarium"]["origin_x"].as_float(), Some(-200.));
    assert_eq!(
        settings["pets"]["pond_turtle"][0]["shell_color"].as_str(),
        Some("amber")
    );
    assert_eq!(traits::axes(&traits::pets(&win)[0]), [19, 0, -20, 11]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn journal_rejects_unrelated_destinations_before_writing() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let folder = root.join("library");
    fs::create_dir_all(&folder).unwrap();
    let library = Uuid::new_v4();
    exchange::create(&folder, library).unwrap();
    for destination in [
        "unrelated.txt",
        "vivarium/cages/not-a-cage.toml",
        "../user.toml",
        "device-sync/other/state.json",
        "startup-pets.json",
    ] {
        let journal = exchange::Journal {
            library,
            revisions: vec![],
            active: None,
            changes: vec![super::local::Change {
                path: destination.into(),
                before: None,
                after: Some("data".into()),
            }],
        };
        let file = root.join("pending.json");
        exchange::save(&file, &journal).unwrap();
        assert!(journal.replay(&root, &folder, &file).is_err());
        assert!(file.exists());
        assert!(!folder.join("revisions").exists());
    }
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn linked_directories_cannot_redirect_sync() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let real = root.join("other");
    fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, root.join("revisions")).unwrap();
    assert!(exchange::history(&root, Uuid::new_v4()).is_err());
    std::os::unix::fs::symlink(&real, root.join("device-sync")).unwrap();
    assert!(exchange::checked(&root, Path::new("device-sync/connections.json")).is_err());
    assert_eq!(fs::read_dir(real).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}
