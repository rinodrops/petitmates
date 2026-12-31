//! The panel is a view of the same draft as the glass on both platforms.
use super::*;
use crate::vivarium::{PartCatalog, library::LibraryWindow};
use serde_json::{Value, json};

pub const WIDTH: f64 = 404.;
pub const HEIGHT: f64 = 420.;

#[derive(serde::Deserialize)]
struct Input {
    tag: isize,
    #[serde(default)]
    value: f64,
}

pub struct Editor {
    pub session: Session,
    window: LibraryWindow,
    ready: bool,
    pub dirty: bool,
}

pub enum Outcome {
    Continue,
    Close,
    Applied(Feet, bool),
}

impl Session {
    pub(super) fn placeable(&self, i: usize, parts: &PartCatalog) -> bool {
        self.draft.instances.get(i).is_some_and(|item| {
            !self.draft.bank.as_ref().is_some_and(|b| b.linked(item))
                && edit::catalog_id(&item.part)
                && parts.contains_key(&item.part)
                && self.preview.inner.w + 2 * vivarium::WALL_GLASS_W
                    >= habitat::logical_width(item.min_width_cm)
                && representative(&self.draft, i) == i
        })
    }

    fn update_lighting(&mut self) -> bool {
        let night = match self.time {
            0 => !(7..18).contains(&chrono::Timelike::hour(&chrono::Local::now())),
            2 => true,
            _ => false,
        };
        std::mem::replace(&mut self.night, night) != night
    }

    fn view(&self, parts: &PartCatalog, error: Option<&str>) -> Value {
        let label = |a, b| jp(self.ja, a, b);
        let inner = self.preview.inner;
        let mut view = json!({
            "tab": self.tab,
            "error": error,
            "cards": [],
            "time": self.time,
            "night": self.night,
            "thermal": self.thermal,
            "readings": self.thermal.then(|| self.heat_readings(parts).into_iter().map(|(index,temp)| json!({"index":index,"temp":temp})).collect::<Vec<_>>()),
            "undo": !self.undo.is_empty(),
            "redo": !self.redo.is_empty(),
            "armed": self.armed.is_some(),
            "width": (inner.w as f64 / PX_PER_CM * 10.).round() / 10.,
        });
        let item = |i: usize| {
            let o = &self.draft.instances[i];
            let p = &parts[&o.part];
            let pose = layout::instance_pose(inner, o, p);
            let category = GROUPS
                .iter()
                .find(|g| g.items.iter().any(|(id, _)| *id == o.part))
                .map(|g| label(g.ja, g.en))
                .unwrap_or("");
            json!({
                "id": o.part,
                "index": i,
                "name": prop_name(&o.part, p, self.ja),
                "category": category,
                "flip": o.flip_x,
                "x": (pose.left + pose.sw / 2. - inner.x as f64) / PX_PER_CM,
                "wall": o.mount == layout::Mount::Wall,
                "size": format!("{:.1} × {:.1} cm", pose.sw / PX_PER_CM, pose.sh / PX_PER_CM),
                "angle": o.angle_deg,
                "scale": (o.scale * 100.).round(),
            })
        };
        match self.tab {
            SELECTION => {
                if let Some(i) = self.selected {
                    let mut selected = item(i);
                    selected["beam"] = json!(self.selected_beam());
                    selected["climbing"] = json!(crate::vivarium::trails::is_part(&self.draft.instances[i].part));
                    if self.selected_beam().is_some() {
                        let inst = &self.draft.instances[i];
                        let pose = layout::instance_pose(inner, inst, &parts[&inst.part]);
                        selected["watts"] = json!(inst.watts);
                        if inst.mount == layout::Mount::Ceiling {
                            selected["drop"] = json!(edit::suspension(pose, inner));
                        }
                    }
                    view["selection"] = selected;
                }
            }
            CATALOG => {
                let mut categories = vec![label("すべて", "All")];
                categories.extend(GROUPS.iter().map(|g| label(g.ja, g.en)));
                let ids: Vec<_> = picker_ids(self.category, parts).collect();
                view["categories"] = json!(categories);
                view["category"] = json!(self.category);
                view["page"] = json!(self.page);
                view["pages"] = json!(ids.len().div_ceil(LIB_PAGE).max(1));
                let page = ids.into_iter().skip(self.page * LIB_PAGE).take(LIB_PAGE);
                view["cards"] = Value::Array(
                    page.enumerate()
                        .map(|(n, id)| {
                            json!({
                                "id": id,
                                "name": prop_name(id, &parts[id], self.ja),
                                "tag": MATERIAL + n as isize,
                                "active": self.armed.as_deref() == Some(id),
                            })
                        })
                        .collect(),
                );
            }
            LIST => {
                view["cards"] = Value::Array(
                    (0..self.draft.instances.len())
                        .filter(|&i| self.placeable(i, parts))
                        .map(|i| {
                            let mut card = item(i);
                            card["active"] = json!(self.selected == Some(i));
                            card
                        })
                        .collect(),
                );
            }
            WATER => {
                if let Some(values) = self.terrain_values(parts) {
                    view["terrain"] = json!({
                        "values": values,
                        "right": self.draft.bank.as_ref().is_some_and(|bank| bank.pool_on_right),
                        "maxStart": inner.w as f64 / PX_PER_CM * 0.8,
                    });
                    if let Some(shore) = self.draft.bank.as_ref().and_then(|b| b.sand_ramp.as_ref())
                    {
                        view["terrain"]["shore"] = json!({
                            "values": shore.values(),
                            "min": vivarium::shore::MIN,
                            "max": shore.limits(inner),
                            "run": vivarium::shore::RUN,
                            "floor": shore.floor_cm(inner),
                            "depth": (self.draft.water.depth_px - self.sand_depth(parts)) / PX_PER_CM,
                        });
                        view["cards"] = json!([{"id":"shore_ramp"}]);
                    } else {
                        view["cards"] = json!([{"id":"water_dish"}]);
                    }
                }
            }
            BACKGROUND => {
                view["page"] = json!(self.bg_page);
                view["pages"] = json!(BACKDROPS.len().div_ceil(BG_PAGE_SIZE));
                view["cards"] = Value::Array(
                    BACKDROPS
                        .iter()
                        .enumerate()
                        .skip(self.bg_page * BG_PAGE_SIZE)
                        .take(BG_PAGE_SIZE)
                        .map(|(i, b)| {
                            json!({
                                "id": b.id,
                                "tag": BG + i as isize,
                                "name": label(b.ja, b.en),
                                "active": self.active_bg() == b.id,
                            })
                        })
                        .collect(),
                );
            }
            _ => {}
        }
        view
    }
}

impl Editor {
    pub fn open(
        lang: &str,
        x: i32,
        y: i32,
        loader: &mut vivarium::LayoutLoader,
        cfg: &VivariumConfig,
    ) -> std::io::Result<Self> {
        let mut window = LibraryWindow::default();
        window.open_editor(lang, x, y)?;
        Ok(Self {
            session: Session::new(loader, cfg, lang == "ja"),
            window,
            ready: false,
            dirty: true,
        })
    }

    pub fn focus(&mut self) -> std::io::Result<()> {
        self.window.send(&json!({"focus":true}))
    }

    pub fn update(&mut self, parts: &PartCatalog, error: Option<&str>) {
        if self.session.thermal {
            self.session.refresh(parts);
        }
        if self.ready
            && let Err(e) = self.window.send(&self.session.view(parts, error))
        {
            eprintln!("Cannot update vivarium inspector: {e}");
        }
    }

    pub fn poll<'a>(
        &mut self,
        loader: &mut vivarium::LayoutLoader,
        habitat: habitat::Habitat,
        residents: impl Iterator<Item = (usize, &'a str, f64)>,
    ) -> Outcome {
        let mut changed = false;
        let mut error = None;
        for _ in 0..64 {
            let Some(line) = self.window.request_line() else {
                break;
            };
            let Ok(Input { tag, value }) = serde_json::from_str(&line) else {
                continue;
            };
            match tag {
                0 => self.ready = true,
                CANCEL => return Outcome::Close,
                APPLY => {
                    let modified = self.session.modified();
                    match self.session.apply(loader, habitat, residents) {
                        Ok(feet) => return Outcome::Applied(feet, modified),
                        Err(msg) => {
                            error = Some(msg);
                            break;
                        }
                    }
                }
                _ => {
                    if let Err(msg) = self.session.change(tag, value, &loader.parts) {
                        error = Some(msg.to_string());
                    }
                    self.dirty |= matches!(tag, PLACED | UNDO | REDO | TERRAIN..=POSITION | SCALE..=DROP | THERMAL | SAND_RAMP..=SHORE_DEPTH | BG..MATERIAL);
                }
            }
            changed = true;
        }
        if !self.window.running() {
            return Outcome::Close;
        }
        if self.session.update_lighting() {
            self.dirty = true;
            changed = true;
        }
        if changed || error.is_some() {
            self.update(&loader.parts, error.as_deref());
        }
        Outcome::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pond() -> (vivarium::LayoutLoader, Session) {
        let mut loader = vivarium::LayoutLoader::preset(habitat::Habitat::Pond);
        let cfg = VivariumConfig {
            logical_w: habitat::logical_width(120),
            logical_h: 416,
            habitat: habitat::Habitat::Pond,
            ..Default::default()
        };
        let state = Session::new(&mut loader, &cfg, true);
        (loader, state)
    }

    #[test]
    fn drawers_preserve_selection_and_list_each_shelter_once() {
        let (loader, mut s) = pond();
        let parts = &loader.parts;
        let selected = s.selected;
        for tab in [CATALOG, LIST, BACKGROUND, ENVIRONMENT, WATER, SELECTION] {
            s.change(1, tab as f64, parts).unwrap();
            assert_eq!(s.selected, selected);
        }
        assert!(!s.modified() && s.undo.is_empty());
        for x in [640., 960.] {
            s.change(1, CATALOG as f64, parts).unwrap();
            assert_eq!(s.category, 0);
            s.change(CATEGORY, 3., parts).unwrap();
            s.change(MATERIAL, 0., parts).unwrap();
            assert!(s.down((x, 240.), parts));
            s.up();
        }
        s.change(1, LIST as f64, parts).unwrap();
        let view = s.view(parts, None);
        let placed = view["cards"].as_array().unwrap();
        assert!(!placed.iter().any(|c| c["id"] == "dinosaur_hide_facade"));
        let skulls = placed
            .iter()
            .filter(|c| c["id"] == "dinosaur_hide")
            .collect::<Vec<_>>();
        assert_eq!(skulls.len(), 2);
        assert_ne!(skulls[0]["index"], skulls[1]["index"]);
        let first = skulls[0]["index"].as_u64().unwrap() as usize;
        s.change(PLACED, first as f64, parts).unwrap();
        assert_eq!(s.selected, Some(first));
        assert_eq!(s.tab, SELECTION);
        let before = s.draft.clone();
        s.change(REMOVE, 0., parts).unwrap();
        assert_eq!(s.draft.instances.len() + 2, before.instances.len());
        s.change(UNDO, 0., parts).unwrap();
        assert_eq!(s.draft, before);
        assert_eq!(s.selected, Some(first));
    }

    #[test]
    fn each_drag_and_slider_gesture_is_one_edit_without_rebuilding_ground() {
        let (loader, mut s) = pond();
        let parts = &loader.parts;
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let initial = builds();
        let original = s.draft.clone();
        s.change(CATEGORY, 5., parts).unwrap();
        s.change(MATERIAL + 2, 0., parts).unwrap();
        assert!(s.down((640., 248.), parts));
        for x in [750., 820., 880.] {
            assert!(s.dragged((x, 250.), parts));
            s.refresh(parts);
        }
        assert!(s.up());
        let placed = s.draft.clone();
        s.change(BEGIN, 0., parts).unwrap();
        for value in [97., 92., 85.] {
            s.change(SCALE, value, parts).unwrap();
            s.refresh(parts);
        }
        s.change(END, 0., parts).unwrap();
        let scaled = s.draft.clone();
        assert_eq!(s.undo.len(), 2);
        s.change(UNDO, 0., parts).unwrap();
        assert_eq!(s.draft, placed);
        s.change(UNDO, 0., parts).unwrap();
        assert_eq!(s.draft, original);
        s.change(REDO, 0., parts).unwrap();
        s.change(REDO, 0., parts).unwrap();
        assert_eq!(s.draft, scaled);
        s.change(UNDO, 0., parts).unwrap();
        s.change(FLIP, 1., parts).unwrap();
        assert!(s.redo.is_empty());
        assert_eq!(builds(), initial);
    }

    #[test]
    fn preview_lighting_never_modifies_the_saved_lamp_or_walk_surface() {
        let (loader, mut s) = pond();
        let original = s.preview.clone();
        assert!(!original.lamps.is_empty());
        s.change(TIME, 2., &loader.parts).unwrap();
        assert!(s.update_lighting());
        assert!(!s.update_lighting());
        let night = s.scene();
        assert!(night.lamps.is_empty());
        assert!(Rc::ptr_eq(&original.occupancy, &night.occupancy));
        assert_eq!(s.preview.lamps, original.lamps);
        assert!(!s.modified());
        s.change(UNDO, 0., &loader.parts).unwrap();
        assert_eq!(s.time, 1);
        assert!(s.update_lighting());
        assert_eq!(s.scene().lamps, original.lamps);
    }
    #[test]
    fn sand_ramp_reuses_the_preview_and_preserves_the_original_ramp() {
        let (loader, mut s) = pond();
        let parts = &loader.parts;
        let inner = s.preview.inner;
        let before = s.draft.clone();
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let initial = builds();
        s.change(1, WATER as f64, parts).unwrap();
        s.change(SAND_RAMP, 1., parts).unwrap();
        s.refresh(parts);
        let v = s.view(parts, None);
        assert!((v["terrain"]["shore"]["floor"].as_f64().unwrap() - 15.6).abs() < 0.01);
        assert!(!s.preview.placed.iter().any(|p| p.part_id == "shore_ramp"));
        s.change(BEGIN, 0., parts).unwrap();
        for width in [11., 12., 22.] {
            s.change(SHORE_FIELD + 1, width, parts).unwrap();
            s.refresh(parts);
        }
        s.change(END, 0., parts).unwrap();
        let shore = |s: &Session| s.draft.bank.as_ref().unwrap().sand_ramp.clone().unwrap();
        assert!((shore(&s).floor_cm(inner) - 12.).abs() < 0.01);
        s.change(UNDO, 0., parts).unwrap();
        assert_eq!(shore(&s).flat_cm, 10.);
        s.change(REDO, 0., parts).unwrap();
        s.refresh(parts);
        assert_eq!(builds(), initial);
        let resolved = layout::assemble(inner, &s.draft, parts, None, s.preview.bank.as_ref());
        assert_eq!(builds(), initial + 1);
        assert!(Rc::ptr_eq(
            s.preview.bank.as_ref().unwrap(),
            resolved.bank.as_ref().unwrap()
        ));
        let left = resolved.turtle_landings[0];
        let rest = resolved.pool_rest_x.unwrap();
        let depth = |x| resolved.depth_at(x, resolved.occupancy.skyline_y(x).unwrap());
        assert_eq!(depth(left), 0.);
        assert!((depth(rest) / PX_PER_CM - 7.).abs() < 0.3);
        for species in ["pond_turtle", "bearded_dragon"] {
            assert!(
                habitat::editor_foothold(
                    &resolved,
                    species,
                    if species == "pond_turtle" { rest } else { 980. },
                    habitat::Habitat::Pond
                )
                .is_some(),
                "{species}"
            );
        }
        let saved = toml::to_string(&s.draft).unwrap();
        let copy: layout::AssemblyConfig = toml::from_str(&saved).unwrap();
        assert_eq!(s.draft, copy);
        s.change(SHORE_DEPTH, 8., parts).unwrap();
        assert!(!edit::walk_changed(&copy, &s.draft, parts));
        s.change(POOL_SIDE, 1., parts).unwrap();
        s.refresh(parts);
        let sum = (inner.x * 2 + inner.w) as f64;
        assert!((left + s.preview.turtle_landings[0] - sum).abs() < 0.01);
        assert!((rest + s.preview.pool_rest_x.unwrap() - sum).abs() < 0.01);
        s.change(POOL_SIDE, 0., parts).unwrap();
        s.change(SAND_RAMP, 0., parts).unwrap();
        s.refresh(parts);
        assert_eq!(
            s.preview
                .placed
                .iter()
                .filter(|p| p.part_id == "shore_ramp")
                .count(),
            1
        );
        assert_eq!(before.water, s.draft.water);
        assert_eq!(before.bank, s.draft.bank);
    }
}
