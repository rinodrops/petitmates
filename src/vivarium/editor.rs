//! Shared in-place editor. The live layout is replaced only after validation and durable storage.
use crate::vivarium::{
    self, VivariumConfig,
    backdrops::ALL as BACKDROPS,
    edit::{self, PX_PER_CM},
    habitat, layout,
};
use std::rc::Rc;

mod inspector;
pub use inspector::{Editor, HEIGHT, Outcome, WIDTH};

pub const PLACED: isize = 15;
pub const UNDO: isize = 16;
pub const REDO: isize = 17;
pub const BEGIN: isize = 18;
pub const END: isize = 19;
pub const TIME: isize = 25;
pub const POSITION: isize = 26;
pub(super) const SAND_RAMP: isize = 42;
const SHORE_FIELD: isize = 43;
const SHORE_DEPTH: isize = 48;

const SELECTION: isize = 0;
const WATER: isize = 1;
const BACKGROUND: isize = 2;
const CATALOG: isize = 3;
const LIST: isize = 4;
const ENVIRONMENT: isize = 5;

pub const LIB_PAGE: usize = 6;
pub const CATEGORY: isize = 10;
pub const PREV: isize = 11;
pub const NEXT: isize = 12;
pub const MATERIAL: isize = 100;
pub const TERRAIN: isize = 20;
pub const SCALE: isize = 30;
pub const ANGLE: isize = 31;
pub const REMOVE: isize = 32;
pub const FLIP: isize = 33;
pub const BEAM: isize = 34;
pub const BEAM_FOCUS: isize = 35;
pub const BEAM_NORMAL: isize = 36;
pub const BEAM_DIFFUSE: isize = 37;
pub use layout::{BEAM_DEFAULT, BEAM_MAX, BEAM_MIN};
const WATTS: isize = 38;
const DROP: isize = 39;
const THERMAL: isize = 49;
pub const CANCEL: isize = 40;
pub const APPLY: isize = 41;
pub const BG: isize = 50;
pub const BG_PAGE_SIZE: usize = 4;
pub const BG_PREV: isize = 13;
pub const BG_NEXT: isize = 14;
pub const POOL_SIDE: isize = 24;
pub struct Category {
    pub ja: &'static str,
    pub en: &'static str,
    pub items: &'static [(&'static str, &'static str)],
}
pub const GROUPS: &[Category] = &[
    Category {
        ja: "浅瀬・陸場",
        en: "Shoreline",
        items: &[
            ("shore_ramp", "上陸台"),
            ("basking_slate", "平石"),
            ("stone_hide_interior", "石のシェルター"),
            ("perch_branch", "登り木"),
        ],
    },
    Category {
        ja: "流木・枝",
        en: "Wood and branches",
        items: &[
            ("climbing_log", "登れる流木"),
            ("climbing_perch", "樹上の足場"),
            ("climbing_trunk", "垂直の幹"),
            ("fork_support", "二股の支持木"),
            ("long_bough", "渡し枝"),
            ("root_arch", "根のアーチ"),
            ("spider_root", "蜘蛛根"),
            ("mopani_stump", "モパニの切株"),
            ("willow_fork", "柳の二股枝"),
            ("shore_root", "岸辺の根"),
            ("cholla", "チョヤ"),
            ("bark_slab", "流木の板"),
            ("wood1", "流木"),
        ],
    },
    Category {
        ja: "シェルター",
        en: "Shelters",
        items: &[
            ("dinosaur_hide", "恐竜の頭骨"),
            ("buffalo_hide", "角付き頭骨"),
            ("cork_tunnel", "コルクトンネル"),
            ("coconut_hide", "ヤシ殻"),
            ("moss_cave", "苔の洞穴"),
            ("sand_burrow", "砂の穴ぐら"),
            ("half_log", "半割り丸太"),
        ],
    },
    Category {
        ja: "石・足場",
        en: "Rocks and ledges",
        items: &[
            ("sandstone_cliff", "登れる砂岩の崖"),
            ("slate_outcrop", "登れる層状の岩"),
            ("slate_steps", "段々岩"),
            ("ochre_ledge", "黄土の岩棚"),
            ("river_rest", "川石"),
            ("stone_bridge", "石橋"),
            ("turtle_raft", "浮き台"),
            ("pebble_cluster", "小石"),
        ],
    },
    Category {
        ja: "植物・小物",
        en: "Plants and dishes",
        items: &[
            ("fern", "シダ"),
            ("desert_grass", "砂漠の草"),
            ("rosette", "ロゼット"),
            ("aloe", "アロエ"),
            ("reed_clump", "アシ"),
            ("moss_pad", "苔"),
            ("leaf_litter", "落ち葉"),
            ("water_dish", "水皿"),
            ("feeding_tile", "餌皿"),
        ],
    },
    Category {
        ja: "照明",
        en: "Lighting",
        items: &[("basking_lamp", "バスキング灯"), ("uvb_tube", "UVB灯")],
    },
];

// Popup index zero lists every placeable prop. Later indices follow GROUPS.
pub fn picker_ids(
    category: usize,
    parts: &vivarium::PartCatalog,
) -> impl Iterator<Item = &'static str> {
    GROUPS
        .iter()
        .enumerate()
        .filter(move |(index, _)| category == 0 || category == index + 1)
        .flat_map(|(_, group)| group.items)
        .map(|&(id, _)| id)
        .filter(|id| parts.contains_key(*id))
}

fn representative(cfg: &vivarium::LayoutConfig, i: usize) -> usize {
    let g = cfg.instances[i].group;
    cfg.instances
        .iter()
        .position(|o| o.group == g && edit::catalog_id(&o.part))
        .unwrap_or(i)
}
pub fn jp(ja: bool, a: &'static str, b: &'static str) -> &'static str {
    if ja { a } else { b }
}

// The editor can change lighting every frame while the backdrop and glass stay fixed.
struct StaticLayers {
    background: vivarium::BackConfig,
    look: vivarium::LookConfig,
    back: vivarium::Framebuffer,
    glass: vivarium::Framebuffer,
}

// Only authoring data is undoable. Never retain raster layers or walk surfaces.
#[derive(Clone)]
struct Snapshot {
    draft: vivarium::LayoutConfig,
    selected: Option<usize>,
    time: u8,
}

pub struct Session {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    gesture: Option<Snapshot>,
    time: u8,
    pub night: bool,
    pub thermal: bool,
    layers: Option<StaticLayers>,
    pub ja: bool,
    pub draft: vivarium::LayoutConfig,
    original: vivarium::LayoutConfig,
    pub inherited_bg: String,
    cage_focus: bool,
    pub preview: Rc<vivarium::CageLayout>,
    rendered: vivarium::LayoutConfig,
    pub selected: Option<usize>,
    pub armed: Option<String>,
    drag: Option<(f64, f64)>,
    pub tab: isize,
    pub category: usize,
    pub page: usize,
    pub bg_page: usize,
}
pub type Feet = Vec<(usize, (f64, f64))>;
impl Session {
    pub fn new(loader: &mut vivarium::LayoutLoader, cfg: &VivariumConfig, ja: bool) -> Self {
        let preview = loader.cage(vivarium::inner_rect(cfg.logical_w, cfg.logical_h));
        let mut draft = loader.current.clone();
        edit::prepare(&mut draft);
        let inherited_bg = cfg.back.image.clone();
        let active_bg = draft.background.as_deref().unwrap_or(&inherited_bg);
        let bg_page = BACKDROPS
            .iter()
            .position(|b| b.id == active_bg)
            .unwrap_or(0)
            / BG_PAGE_SIZE;
        let selected = preview
            .placed
            .iter()
            .find(|p| p.part_id == "basking_lamp")
            .or_else(|| preview.placed.iter().find(|p| edit::catalog_id(&p.part_id)))
            .filter(|p| {
                draft
                    .instances
                    .get(p.index)
                    .is_some_and(|item| item.part == p.part_id)
            })
            .map(|p| representative(&draft, p.index));
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            time: 1,
            night: false,
            thermal: false,
            layers: None,
            ja,
            inherited_bg,
            cage_focus: false,
            rendered: draft.clone(),
            original: draft.clone(),
            draft,
            preview,
            selected,
            armed: None,
            drag: None,
            tab: SELECTION,
            category: 0,
            page: 0,
            bg_page,
        }
    }
    pub fn layers(
        &mut self,
        cfg: &VivariumConfig,
        look: &vivarium::LookConfig,
    ) -> (vivarium::Framebuffer, vivarium::Framebuffer) {
        if self.layers.as_ref().is_none_or(|layers| {
            layers.background != cfg.back
                || !layers.look.glass_eq(look)
                || (layers.back.w, layers.back.h) != cfg.pixel_size()
        }) {
            let (back, glass) = vivarium::static_layers(cfg, look);
            self.layers = Some(StaticLayers {
                background: cfg.back.clone(),
                look: look.clone(),
                back,
                glass,
            });
        }
        let layers = self.layers.as_ref().unwrap();
        (layers.back.clone(), layers.glass.clone())
    }

    pub fn active_bg(&self) -> &str {
        self.draft
            .background
            .as_deref()
            .unwrap_or(&self.inherited_bg)
    }
    pub fn selected_beam(&self) -> Option<u8> {
        let item = self.draft.instances.get(self.selected?)?;
        (item.part == "basking_lamp").then_some(item.beam_deg)
    }
    pub fn terrain_values(&self, parts: &vivarium::PartCatalog) -> Option<[f64; 4]> {
        let b = self.draft.bank.as_ref()?;
        let inner = self.preview.inner;
        let vals = [
            self.draft.water.depth_px / PX_PER_CM,
            self.sand_depth(parts) / PX_PER_CM,
            b.start_fraction * inner.w as f64 / PX_PER_CM,
            b.rise_px as f64 / PX_PER_CM,
        ];
        Some(vals)
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            draft: self.draft.clone(),
            selected: self.selected,
            time: self.time,
        }
    }

    fn record(&mut self, before: Snapshot) {
        if self.draft != before.draft || self.time != before.time {
            if self.undo.len() == 100 {
                self.undo.remove(0);
            }
            self.undo.push(before);
            self.redo.clear();
        }
    }

    fn finish_gesture(&mut self) {
        if let Some(before) = self.gesture.take() {
            self.record(before);
        }
        self.drag = None;
    }

    fn history(&mut self, undo: bool) {
        self.finish_gesture();
        let current = self.snapshot();
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(state) = from.pop() {
            to.push(current);
            self.draft = state.draft;
            self.time = state.time;
            self.selected = state.selected;
            self.armed = None;
            if matches!(self.tab, CATALOG | LIST) {
                self.tab = SELECTION;
            }
        }
    }

    pub fn change(
        &mut self,
        tag: isize,
        value: f64,
        parts: &vivarium::PartCatalog,
    ) -> Result<(), &'static str> {
        match tag {
            BEGIN => {
                self.finish_gesture();
                self.gesture = Some(self.snapshot());
            }
            END => self.finish_gesture(),
            UNDO | REDO => self.history(tag == UNDO),
            _ => {
                let before = self.gesture.is_none().then(|| self.snapshot());
                self.perform(tag, value, parts)?;
                if let Some(snapshot) = before {
                    self.record(snapshot);
                }
            }
        }
        Ok(())
    }

    fn sand_depth(&self, parts: &vivarium::PartCatalog) -> f64 {
        self.draft
            .bank
            .as_ref()
            .and_then(|b| b.sand_px)
            .or_else(|| {
                self.draft
                    .substrate
                    .as_ref()
                    .and_then(|id| parts.get(id))
                    .map(|p| p.dest_h)
            })
            .unwrap_or(23) as f64
    }

    fn edit_shore(
        &mut self,
        tag: isize,
        value: f64,
        parts: &vivarium::PartCatalog,
    ) -> Result<(), &'static str> {
        let inner = self.preview.inner;
        let sand = self.sand_depth(parts);
        let old = self.draft.clone();
        let Some(bank) = self.draft.bank.as_mut() else {
            return Ok(());
        };
        if tag == SAND_RAMP {
            if (value != 0.) == bank.sand_ramp.is_some() {
                return Ok(());
            }
            if let Some(shore) = bank.sand_ramp.take() {
                self.draft.water.depth_px = shore.previous_depth_px;
            } else {
                // Link the selected ramp, otherwise the existing ramp at the pool edge.
                let ramp = self
                    .selected
                    .and_then(|i| old.instances.get(i))
                    .filter(|p| p.part == "shore_ramp")
                    .or_else(|| {
                        old.instances.iter().find(|p| {
                            p.part == "shore_ramp"
                                && p.flip_x != bank.pool_on_right
                                && parts.get(&p.part).is_some_and(|part| {
                                    let pose = layout::instance_pose(inner, p, part);
                                    let x = (pose.left + pose.sw / 2. - inner.x as f64)
                                        / inner.w as f64;
                                    bank.from_pool_side(x) < bank.start_fraction
                                })
                        })
                    });
                let shore = vivarium::shore::SandRamp::new(
                    inner,
                    ramp.and_then(|r| r.group),
                    old.water.depth_px,
                )
                .ok_or(jp(
                    self.ja,
                    "内幅が足りません。ケージを広げてください。",
                    "Widen the cage to fit both banks.",
                ))?;
                bank.sand_ramp = Some(shore);
                self.draft.water.depth_px = sand + 7. * PX_PER_CM;
                if self
                    .selected
                    .is_some_and(|i| bank.linked(&old.instances[i]))
                {
                    self.selected = None;
                }
            }
        } else if let Some(shore) = &mut bank.sand_ramp {
            if tag == SHORE_DEPTH {
                self.draft.water.depth_px =
                    sand + (value.clamp(3., 8.5) * 10.).round() / 10. * PX_PER_CM;
                return Ok(());
            }
            shore.set(inner, (tag - SHORE_FIELD) as usize, value);
        }
        edit::follow_ground(&mut self.draft, &old, inner, parts);
        Ok(())
    }

    fn perform(
        &mut self,
        tag: isize,
        value: f64,
        parts: &vivarium::PartCatalog,
    ) -> Result<(), &'static str> {
        let inner = self.preview.inner;
        let ja = self.ja;
        if !value.is_finite() {
            return Ok(());
        }
        self.cage_focus = false;
        match tag {
            1 if (0.0..=ENVIRONMENT as f64).contains(&value) => {
                if value as isize == CATALOG && self.tab != CATALOG {
                    self.category = 0;
                    self.page = 0;
                }
                self.tab = value as isize;
                self.armed = None;
            }
            CATEGORY if (0.0..=GROUPS.len() as f64).contains(&value) => {
                self.category = value as usize;
                self.page = 0;
                self.armed = None;
            }
            PLACED => {
                let i = value as usize;
                if value >= 0. && self.placeable(i, parts) {
                    self.selected = Some(i);
                    self.tab = SELECTION;
                    self.armed = None;
                }
            }
            TIME if (0.0..=2.0).contains(&value) => self.time = value as u8,
            POSITION => {
                if let Some(i) = self.selected {
                    let inst = &self.draft.instances[i];
                    let pose = layout::instance_pose(inner, inst, &parts[&inst.part]);
                    let (s, a) = (inst.scale, inst.angle_deg);
                    let pt = (inner.x as f64 + value * PX_PER_CM, pose.top + pose.sh);
                    edit::transform(&mut self.draft, inner, parts, i, Some(pt), s, a);
                }
            }
            POOL_SIDE => edit::set_pool_side(&mut self.draft, inner, parts, value == 1.),
            BG_PREV => self.bg_page = self.bg_page.saturating_sub(1),
            BG_NEXT => self.bg_page = (self.bg_page + 1).min((BACKDROPS.len() - 1) / BG_PAGE_SIZE),
            PREV => {
                self.armed = None;
                self.page = self.page.saturating_sub(1);
            }
            NEXT => {
                self.armed = None;
                self.page = (self.page + 1)
                    .min(picker_ids(self.category, parts).count().saturating_sub(1) / LIB_PAGE)
            }
            MATERIAL.. if tag < MATERIAL + LIB_PAGE as isize => {
                if let Some(id) = picker_ids(self.category, parts)
                    .nth(self.page * LIB_PAGE + (tag - MATERIAL) as usize)
                {
                    if id == "basking_lamp" && edit::lamps_full(&self.draft) {
                        return Err(jp(
                            ja,
                            "バスキング灯は2灯までです。",
                            "Up to two basking lamps.",
                        ));
                    }
                    self.armed = if self.armed.as_deref() == Some(id) {
                        None
                    } else {
                        Some(id.into())
                    };
                    self.drag = None;
                }
            }
            THERMAL => self.thermal = value != 0.,
            WATTS | DROP => {
                if let Some(item) = self.selected.and_then(|i| self.draft.instances.get_mut(i))
                    && item.part == "basking_lamp"
                {
                    if tag == WATTS {
                        item.watts = (value.clamp(0., 100.) / 5.).round() as u8 * 5;
                    } else if item.mount == layout::Mount::Ceiling {
                        let pose = layout::instance_pose(inner, item, &parts[&item.part]);
                        edit::suspend(item, pose, inner, value);
                    }
                }
            }
            BEAM..=BEAM_DIFFUSE => {
                if let Some(item) = self.selected.and_then(|i| self.draft.instances.get_mut(i))
                    && item.part == "basking_lamp"
                {
                    item.beam_deg = match tag {
                        BEAM_FOCUS => BEAM_MIN,
                        BEAM_NORMAL => BEAM_DEFAULT,
                        BEAM_DIFFUSE => BEAM_MAX,
                        _ => (value.round() as u8).clamp(BEAM_MIN, BEAM_MAX),
                    };
                }
            }
            FLIP => {
                if let Some(i) = self.selected {
                    edit::set_flipped(&mut self.draft, i, value != 0.);
                }
            }
            REMOVE => self.remove(),
            BG..MATERIAL => {
                if let Some(b) = BACKDROPS.get((tag - BG) as usize) {
                    self.draft.background = Some(b.id.into());
                }
            }
            SCALE | ANGLE => {
                if let Some(i) = self.selected {
                    let inst = &self.draft.instances[i];
                    let (scale, angle) = if tag == SCALE {
                        (value.round().clamp(50., 150.) / 100., inst.angle_deg)
                    } else {
                        (inst.scale, value.round().clamp(-180., 180.))
                    };
                    if !edit::transform(&mut self.draft, inner, parts, i, None, scale, angle) {
                        return Err(jp(
                            ja,
                            "この向き・寸法では収まりません。",
                            "This size or angle does not fit.",
                        ));
                    }
                }
            }
            SAND_RAMP..=SHORE_DEPTH => self.edit_shore(tag, value, parts)?,
            TERRAIN..=23
                if self
                    .draft
                    .bank
                    .as_ref()
                    .is_some_and(|b| b.sand_ramp.is_none()) =>
            {
                let (lo, hi) = [
                    (3., 16.),
                    (1., 5.),
                    (0., inner.w as f64 / PX_PER_CM * 0.80),
                    (4., 15.),
                ][(tag - TERRAIN) as usize];
                edit::terrain(
                    &mut self.draft,
                    inner,
                    parts,
                    tag - TERRAIN,
                    (value.clamp(lo, hi) * 10.).round() / 10.,
                );
            }
            _ => {}
        }
        Ok(())
    }
    fn remove(&mut self) {
        if let Some(i) = self.selected.take() {
            let group = self.draft.instances[i].group;
            self.draft.instances.retain(|o| o.group != group);
        }
        self.drag = None;
        self.cage_focus = false;
    }
    #[cfg(target_os = "macos")]
    pub fn delete_focused(&mut self) -> bool {
        if self.cage_focus && self.tab == 0 && self.selected.is_some() {
            let before = self.snapshot();
            self.remove();
            self.record(before);
            true
        } else {
            false
        }
    }
    pub fn down(&mut self, (x, y): (f64, f64), parts: &vivarium::PartCatalog) -> bool {
        let inner = self.preview.inner;
        self.finish_gesture();
        let mut before = self.snapshot();
        let selected = if let Some(id) = self.armed.take() {
            let Some(i) = edit::add(&mut self.draft, &id, parts) else {
                return false;
            };
            let angle = self.draft.instances[i].angle_deg;
            if !edit::transform(&mut self.draft, inner, parts, i, Some((x, y)), 1., angle) {
                self.draft.instances.truncate(i);
                return false;
            } else {
                Some(i)
            }
        } else {
            let hit =
                edit::hit(&self.draft, inner, parts, x, y).map(|i| representative(&self.draft, i));
            // Undoing a move keeps the moved object selected.
            before.selected = hit;
            hit
        };
        let terrain_hit = self
            .draft
            .bank
            .as_ref()
            .is_some_and(|b| b.sand_ramp.is_some())
            && y >= (inner.y + inner.h) as f64
                - edit::ground(&self.draft, inner, parts, x - inner.x as f64);
        if selected.is_none()
            && self.draft.bank.is_some()
            && (terrain_hit || self.preview.depth_at(x, y) > 0.)
        {
            self.tab = WATER;
            self.cage_focus = false;
            return false;
        }
        self.selected = selected;
        self.cage_focus = selected.is_some();
        self.drag = selected.map(|i| {
            let o = &self.draft.instances[i];
            let p = layout::instance_pose(inner, o, &parts[&o.part]);
            (p.left + p.sw / 2. - x, p.top + p.sh - y)
        });
        if selected.is_some() {
            self.gesture = Some(before);
            self.tab = SELECTION;
        }

        self.selected.is_some()
    }
    pub fn dragged(&mut self, (x, y): (f64, f64), parts: &vivarium::PartCatalog) -> bool {
        let (Some((dx, dy)), Some(i)) = (self.drag, self.selected) else {
            return false;
        };
        let inst = &mut self.draft.instances[i];
        let (s, a) = (inst.scale, inst.angle_deg);
        if inst.part == "basking_lamp" && inst.mount == layout::Mount::Ceiling {
            let inner = self.preview.inner;
            let pose = layout::instance_pose(inner, inst, &parts[&inst.part]);
            let drop = edit::suspension(pose, inner) + (y + dy - pose.top - pose.sh) / PX_PER_CM;
            edit::suspend(inst, pose, inner, drop);
        }
        edit::transform(
            &mut self.draft,
            self.preview.inner,
            parts,
            i,
            Some((x + dx, y + dy)),
            s,
            a,
        )
    }
    pub fn up(&mut self) -> bool {
        if self.drag.is_none() {
            return false;
        }
        self.finish_gesture();
        true
    }
    pub fn apply<'a>(
        &mut self,
        loader: &mut vivarium::LayoutLoader,
        habitat: habitat::Habitat,
        residents: impl Iterator<Item = (usize, &'a str, f64)>,
    ) -> Result<Feet, String> {
        if !self.modified() {
            return Ok(Vec::new());
        }
        let parts = &loader.parts;
        let inner = self.preview.inner;
        let ja = self.ja;
        self.refresh(parts);
        let walk = edit::walk_changed(&self.original, &self.draft, parts);
        let candidate = if walk {
            Rc::new(layout::assemble(
                inner,
                &self.draft,
                parts,
                None,
                self.preview.bank.as_ref(),
            ))
        } else {
            self.preview.clone()
        };
        let old = loader.cage(inner);
        let doors = |c: &vivarium::CageLayout| {
            c.placed
                .iter()
                .filter_map(|p| p.shelter_door().map(|door| (p.index, door)))
                .collect::<Vec<_>>()
        };
        let paths_changed = walk
            || old.waterline != candidate.waterline
            || old.water_bounds != candidate.water_bounds
            || !old
                .lamps
                .iter()
                .map(|l| l.origin.0)
                .eq(candidate.lamps.iter().map(|l| l.origin.0));
        let doors_changed = doors(&old) != doors(&candidate);
        let landings_changed = old.turtle_landings != candidate.turtle_landings;
        let mut feet = Vec::new();

        for (index, species, x) in residents {
            let uses_changed_target = if species == "pond_turtle" {
                landings_changed
            } else {
                doors_changed
            };
            if paths_changed || uses_changed_target {
                let side = |cfg: &vivarium::LayoutConfig| {
                    cfg.bank.as_ref().is_some_and(|b| b.pool_on_right)
                };
                let preferred = if side(&self.original) != side(&self.draft) {
                    (2 * inner.x + inner.w) as f64 - x
                } else {
                    x
                };
                if let Some(foot) =
                    habitat::editor_foothold(&candidate, species, preferred, habitat)
                {
                    feet.push((index, foot));
                } else {
                    return Err(if species == "pond_turtle" {
                        jp(
                            ja,
                            "呼吸と上陸ができる水底を残してください。",
                            "Keep a pool with a reachable breathing spot and bank.",
                        )
                    } else {
                        jp(
                            ja,
                            "歩いて移動できる陸場を残してください。",
                            "Keep a connected dry walking area.",
                        )
                    }
                    .into());
                }
            }
        }
        loader.save(&self.draft, candidate).map_err(|err| {
            format!(
                "{} ({err})",
                jp(ja, "保存できませんでした", "Could not save")
            )
        })?;
        Ok(feet)
    }
    pub(super) fn changed_ground(&self, parts: &vivarium::PartCatalog) -> bool {
        edit::walk_changed(&self.original, &self.draft, parts)
    }
    pub fn modified(&self) -> bool {
        self.original != self.draft
    }
    pub fn refresh(&mut self, parts: &vivarium::PartCatalog) {
        if self.rendered == self.draft {
            return;
        }
        let same = self.rendered.bank == self.draft.bank
            && self.rendered.substrate == self.draft.substrate;
        let inner = self.preview.inner;
        let mut preview = layout::assemble(
            inner,
            &self.draft,
            parts,
            Some(&self.preview),
            self.preview.bank.as_ref().filter(|_| same),
        );
        if self.draft.bank != self.original.bank {
            let bottom = (inner.y + inner.h) as f64;
            preview.preview_water_floor = Some(
                (0..inner.w)
                    .map(|x| bottom - edit::ground(&self.draft, inner, parts, x as f64 + 0.5))
                    .collect(),
            );
        }
        self.preview = Rc::new(preview);
        self.rendered = self.draft.clone();
    }
    // The time preview affects only the editor. Keep the authored lamp and
    // resident targets in the unmodified scene used by apply().
    pub fn scene(&self) -> Rc<vivarium::CageLayout> {
        let mut scene = self.preview.clone();
        if self.night && !scene.lamps.is_empty() {
            Rc::make_mut(&mut scene).lamps.clear();
        }
        scene
    }

    pub fn outline(
        &self,
        fb: &mut vivarium::Framebuffer,
        cfg: &VivariumConfig,
        parts: &vivarium::PartCatalog,
    ) {
        if self.night {
            for px in fb.rgba.chunks_exact_mut(4) {
                for (c, gain) in px.iter_mut().zip([110u16, 145, 197]) {
                    *c = (*c as u16 * gain >> 8) as u8;
                }
            }
        }
        if self.selected.is_some_and(|i| super::trails::is_part(&self.draft.instances[i].part)) {
            self.preview.trails.outline(fb, cfg);
        }
        let Some(i) = self.selected else { return };
        let inst = &self.draft.instances[i];
        let pts = edit::corners(layout::instance_pose(
            self.preview.inner,
            inst,
            &parts[&inst.part],
        ));
        for i in 0..4 {
            let px = |(x, y): (f64, f64)| {
                (
                    x * fb.w as f64 / cfg.logical_w as f64,
                    y * fb.h as f64 / cfg.logical_h as f64,
                )
            };
            let (x, y) = px(pts[i]);
            let (u, v) = px(pts[(i + 1) % 4]);
            let n = (x - u).abs().max((y - v).abs()).ceil() as usize;
            for j in 0..n {
                let t = j as f64 / n as f64;
                let a = (x + (u - x) * t).round() as i32;
                let b = (y + (v - y) * t).round() as i32;
                let radius = (cfg.backing_scale * 0.85).floor().max(0.) as i32;
                for y in (b - radius).max(0)..=(b + radius).min(fb.h as i32 - 1) {
                    for x in (a - radius).max(0)..=(a + radius).min(fb.w as i32 - 1) {
                        let k = (y as usize * fb.w as usize + x as usize) * 4;
                        fb.rgba[k..k + 4].copy_from_slice(&[255, 255, 255, 245]);
                    }
                }
            }
        }
    }
}

pub fn prop_name(id: &str, part: &layout::Part, ja: bool) -> String {
    if ja {
        if let Some((_, label)) = GROUPS
            .iter()
            .flat_map(|g| g.items)
            .find(|(key, _)| *key == id)
        {
            return label.to_string();
        }
    }
    part.name.replace(" Interior", "")
}
pub fn art(parts: &vivarium::PartCatalog, id: &str) -> Option<image::RgbaImage> {
    let p = parts.get(id)?;
    const PROP_W: f64 = 144.;
    const PROP_ART_H: u32 = 84;
    let factor = ((PROP_W - 16.) / p.dest_w as f64).min(PROP_ART_H as f64 / p.dest_h as f64);
    let width = (2. * factor * p.dest_w as f64).round().max(1.) as u32;
    let height = (2. * factor * p.dest_h as f64).round().max(1.) as u32;
    let thumbnail = |p: &layout::Part| {
        let raw =
            image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(p.img_w, p.img_h, p.rgba.as_slice())
                .unwrap();
        image::imageops::thumbnail(&raw, width, height)
    };
    let mut image = thumbnail(p);
    if let Some(front) = edit::facade(id).and_then(|id| parts.get(id)) {
        image::imageops::overlay(&mut image, &thumbnail(front), 0, 0);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::habitat::Habitat;
    use std::fs;

    fn residents() -> impl Iterator<Item = (usize, &'static str, f64)> {
        [(0, "bearded_dragon", 1039.), (1, "pond_turtle", 390.)].into_iter()
    }

    #[test]
    fn two_lamps_keep_independent_settings_and_share_the_walk_surface() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("lights.toml");
        let pond = Habitat::Pond;
        fs::write(&path, pond.builtin()).unwrap();
        let load = || vivarium::LayoutLoader::saved(path.clone(), pond).unwrap();
        let mut loader = load();
        let cfg = VivariumConfig {
            habitat: pond,
            logical_w: 1280,
            logical_h: 416,
            ..Default::default()
        };
        let mut s = Session::new(&mut loader, &cfg, true);
        let parts = &loader.parts;
        let original = s.preview.lamps[0];
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let before = builds();
        s.change(THERMAL, 1., parts).unwrap();
        assert!(!s.modified());
        s.change(CATEGORY, GROUPS.len() as f64, parts).unwrap();
        s.change(MATERIAL, 0., parts).unwrap();
        assert!(s.down((80., 60.), parts));
        s.up();
        let i = s.selected.unwrap();
        assert!(s.change(MATERIAL, 0., parts).is_err());
        assert!(edit::add(&mut s.draft, "basking_lamp", parts).is_none());
        for (tag, value) in [(DROP, 1.5), (WATTS, 35.), (BEAM, 68.)] {
            s.change(tag, value, parts).unwrap();
        }
        s.refresh(parts);
        let readings = |s: &Session| s.heat_readings(parts)[0].1;
        let mut last = readings(&s);
        for (tag, value) in [(DROP, 7.5), (WATTS, 65.), (BEAM, 35.)] {
            s.change(tag, value, parts).unwrap();
            s.refresh(parts);
            assert!(
                readings(&s) > last,
                "No heat increase at tag {tag} from {last} to {}",
                readings(&s)
            );
            last = readings(&s);
            assert_eq!(s.preview.lamps[0], original);
        }
        assert_eq!(s.draft.instances[i].y, 80.);
        s.change(ANGLE, 15., parts).unwrap();
        s.change(SCALE, 110., parts).unwrap();
        s.change(POSITION, 12., parts).unwrap();
        let item = &s.draft.instances[i];
        let pose = layout::instance_pose(s.preview.inner, item, &parts[&item.part]);
        assert!((edit::suspension(pose, s.preview.inner) - 7.5).abs() < 1e-5);
        s.change(WATTS, 0., parts).unwrap();
        s.refresh(parts);
        assert_eq!(s.preview.lamps, vec![original]);
        s.change(UNDO, 0., parts).unwrap();
        s.change(REMOVE, 0., parts).unwrap();
        s.refresh(parts);
        assert_eq!(s.preview.lamps, vec![original]);
        s.change(UNDO, 0., parts).unwrap();
        s.refresh(parts);
        assert_eq!(s.preview.lamps.len(), 2);
        s.night = true;
        assert!(s.scene().lamps.is_empty());
        // The left lamp moved over the shallow water, the right stayed on land.
        let night = s.heat_readings(parts);
        assert_eq!((night[0].1, night[1].1), (23., 22.));
        s.apply(&mut loader, pond, residents()).unwrap();
        assert_eq!(builds(), before);
        let mut restored = load();
        let reopened = Session::new(&mut restored, &cfg, true);
        assert!(!reopened.thermal);
        assert_eq!(reopened.preview.lamps, s.preview.lamps);
        assert_eq!(reopened.draft, s.draft);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lamp_spread_is_visual_only_and_survives_reopening() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("lamp.toml");
        let pond = Habitat::Pond;
        fs::write(&path, pond.builtin()).unwrap();
        let load = || vivarium::LayoutLoader::saved(path.clone(), pond).unwrap();
        let mut loader = load();
        let cfg = VivariumConfig {
            habitat: pond,
            logical_w: 1280,
            logical_h: 480,
            ..Default::default()
        };
        let mut editor = Session::new(&mut loader, &cfg, true);
        let old = editor.preview.clone();
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let before = builds();
        let index = |id: &str| old.placed.iter().find(|p| p.part_id == id).unwrap().index;
        editor.selected = Some(index("uvb_tube"));
        assert_eq!(editor.selected_beam(), None);
        editor.change(BEAM_FOCUS, 0., &loader.parts).unwrap();
        assert!(!editor.modified());
        editor.selected = Some(index("basking_lamp"));
        assert_eq!(editor.selected_beam(), Some(50));
        for (tag, value, expected) in [
            (BEAM_FOCUS, 0., 10),
            (BEAM_DIFFUSE, 0., 90),
            (BEAM_NORMAL, 0., 50),
            (BEAM, -5., 10),
            (BEAM, 200., 90),
            (BEAM, 67.9, 68),
        ] {
            editor.change(tag, value, &loader.parts).unwrap();
            editor.refresh(&loader.parts);
            assert_eq!(editor.selected_beam(), Some(expected));
            assert!(Rc::ptr_eq(&old.occupancy, &editor.preview.occupancy));
            assert_eq!(old.lamps[0].origin, editor.preview.lamps[0].origin);
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), pond.builtin());
        assert!(
            editor
                .apply(&mut loader, pond, residents())
                .unwrap()
                .is_empty()
        );
        assert_eq!(builds(), before);
        let saved = load();
        assert_eq!(saved.current.instances[index("basking_lamp")].beam_deg, 68);
        assert_eq!(
            fs::read_to_string(&path)
                .unwrap()
                .matches("beam_deg")
                .count(),
            1
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sand_ramp_survives_apply_reopen_and_depth_only_edits() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("shore.toml");
        let pond = Habitat::Pond;
        fs::write(&path, pond.builtin()).unwrap();
        let cfg = VivariumConfig {
            habitat: pond,
            logical_w: 1280,
            logical_h: 480,
            ..Default::default()
        };
        let load = || vivarium::LayoutLoader::saved(path.clone(), pond).unwrap();
        let mut loader = load();
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let mut session = Session::new(&mut loader, &cfg, false);
        let before = builds();
        for (tag, value) in [(SAND_RAMP, 1.), (SHORE_FIELD + 1, 13.6)] {
            session.change(tag, value, &loader.parts).unwrap();
            session.refresh(&loader.parts);
        }
        assert_eq!(builds(), before);
        assert_eq!(
            session.apply(&mut loader, pond, residents()).unwrap().len(),
            2
        );
        assert_eq!(builds(), before + 1);
        let mut loader = load();
        let mut reopened = Session::new(&mut loader, &cfg, false);
        assert_eq!(reopened.draft, session.draft);
        assert_eq!(reopened.preview.turtle_landings.len(), 2);
        let before = builds();
        reopened.change(SHORE_DEPTH, 7.5, &loader.parts).unwrap();
        reopened.apply(&mut loader, pond, residents()).unwrap();
        assert_eq!(builds(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pond_session_validates_before_saving_and_reuses_the_walk_surface() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("pond.toml");
        let pond = Habitat::Pond;
        fs::write(&path, pond.builtin()).unwrap();
        let cfg = VivariumConfig {
            habitat: pond,
            logical_w: 1280,
            logical_h: 480,
            ..Default::default()
        };
        let load = || vivarium::LayoutLoader::saved(path.clone(), pond).unwrap();
        let mut loader = load();
        let builds = || vivarium::occupancy::WALK_BUILDS.with(|n| n.get());
        let mut session = Session::new(&mut loader, &cfg, false);
        let before = builds();
        assert!(
            session
                .apply(&mut loader, pond, residents())
                .unwrap()
                .is_empty()
        );
        session.change(TERRAIN, 3., &loader.parts).unwrap();
        session.refresh(&loader.parts);
        assert_eq!(builds(), before);
        assert!(
            session
                .apply(&mut loader, pond, residents())
                .unwrap_err()
                .contains("breathing")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), pond.builtin());
        assert!(session.modified());

        let before = builds();
        let parts = &loader.parts;
        session.change(1, 0., parts).unwrap();
        assert_eq!(session.category, 0);
        session.change(CATEGORY, 5., parts).unwrap();
        session.change(MATERIAL, 0., parts).unwrap();
        assert!(session.down((848., 244.), parts));
        assert!(session.dragged((940., 276.), parts));
        session.up();
        for (tag, value) in [(SCALE, 85.), (ANGLE, 12.), (FLIP, 1.)] {
            session.change(tag, value, parts).unwrap();
            session.refresh(parts);
        }
        let placed = session.draft.clone();
        session.change(MATERIAL + 1, 0., parts).unwrap();
        assert!(session.down((480., 250.), parts));
        session.up();
        session.change(REMOVE, 0., parts).unwrap();
        assert_eq!(session.draft, placed);
        for (tag, value) in [
            (TERRAIN, 9.),
            (TERRAIN + 1, 2.),
            (TERRAIN + 2, 42.),
            (TERRAIN + 3, 9.),
            (POOL_SIDE, 1.),
            (BG + 1, 0.),
        ] {
            session.change(tag, value, parts).unwrap();
            session.refresh(parts);
        }
        assert_eq!(builds(), before);
        let feet = session.apply(&mut loader, pond, residents()).unwrap();
        assert_eq!(feet.len(), 2);
        assert_eq!(builds(), before + 1);
        let mut restored = load();
        assert_eq!(restored.current, session.draft);
        let fern = restored.current.instances.last().unwrap();
        assert_eq!(fern.part, "fern");
        assert!(fern.flip_x);
        assert_eq!((fern.scale, fern.angle_deg), (0.85, 12.));
        let mut backdrop = Session::new(&mut restored, &cfg, false);
        let before = builds();
        for i in 0..BACKDROPS.len() {
            backdrop
                .change(BG + i as isize, 0., &restored.parts)
                .unwrap();
            assert_eq!(backdrop.active_bg(), BACKDROPS[i].id);
        }
        assert!(
            backdrop
                .apply(&mut restored, pond, residents())
                .unwrap()
                .is_empty()
        );
        assert_eq!(builds(), before);

        let mut stale = Session::new(&mut restored, &cfg, false);
        stale.change(BG, 0., &restored.parts).unwrap();
        let external = dir.join("other.toml");
        fs::write(&external, pond.builtin()).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&external)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        fs::rename(&external, &path).unwrap();
        assert!(stale.apply(&mut restored, pond, residents()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), pond.builtin());
        fs::remove_dir_all(&dir).unwrap();
    }
}
