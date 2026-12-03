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

fn fixture(root: &Path, active: u64) {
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
    let mut ids = BTreeSet::new();
    for h in [Habitat::Dry, Habitat::Pond, Habitat::Shelters] {
        let cfg: vivarium::AssemblyConfig = toml::from_str(h.builtin()).unwrap();
        ids.extend(cfg.substrate);
        ids.extend(cfg.instances.into_iter().map(|i| i.part));
    }
    e.run(
        root,
        folder,
        &serde_json::from_value(req).unwrap(),
        &ids,
        false,
        |_| Ok(()),
    )
    .unwrap()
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
    fs::write(&p,"[pets]\npond_turtle=[{id='a',name='Kai',shell_color='green',skin_color='gold'},{id='b',name='Kai'}]\n").unwrap();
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
