//! Transactional edits in logical cage coordinates. Instances retain their preset anchors until moved.
use super::layout::{
    AssemblyConfig, HAnchor, Instance, Layer, Mount, PartCatalog, Pose, instance_pose,
};
use super::{InnerRect, WALL_GLASS_W, habitat};

pub const PX_PER_CM: f64 = 32.0 / 3.0;

pub fn facade(id: &str) -> Option<&'static str> {
    match id {
        "stone_hide_interior" => Some("stone_hide"),
        "cork_tunnel" => Some("cork_tunnel_facade"),
        "dinosaur_hide" => Some("dinosaur_hide_facade"),
        "buffalo_hide" => Some("buffalo_hide_facade"),
        _ => None,
    }
}

pub fn catalog_id(id: &str) -> bool {
    !id.ends_with("_facade")
        && !matches!(
            id,
            "stone_hide" | "level_sand" | "fine_sand" | "fine_gravel" | "forest_soil" | "soil01"
        )
}

pub fn prepare(cfg: &mut AssemblyConfig) {
    let mut next = cfg
        .instances
        .iter()
        .filter_map(|i| i.group)
        .max()
        .unwrap_or(0);
    for i in 0..cfg.instances.len() {
        if cfg.instances[i].group.is_some() {
            continue;
        }
        next += 1;
        let inst = &cfg.instances[i];
        let partner = facade(&inst.part).and_then(|id| {
            cfg.instances.iter().position(|other| {
                other.part == id
                    && other.group.is_none()
                    && other.center_fraction == inst.center_fraction
                    && (
                        other.x,
                        other.y,
                        other.scale,
                        other.angle_deg,
                        other.flip_x,
                        other.h_anchor,
                    ) == (
                        inst.x,
                        inst.y,
                        inst.scale,
                        inst.angle_deg,
                        inst.flip_x,
                        inst.h_anchor,
                    )
            })
        });
        if let Some(j) = partner {
            cfg.instances[j].group = Some(next);
        }
        cfg.instances[i].group = Some(next);
    }
}

pub fn hit(
    cfg: &AssemblyConfig,
    inner: InnerRect,
    parts: &PartCatalog,
    x: f64,
    y: f64,
) -> Option<usize> {
    for layer in [Layer::Front, Layer::Back] {
        for (i, inst) in cfg.instances.iter().enumerate().rev() {
            if cfg.bank.as_ref().is_some_and(|b| b.linked(inst))
                || inst.layer != layer
                || inner.w + 2 * WALL_GLASS_W < habitat::logical_width(inst.min_width_cm)
            {
                continue;
            }
            let Some(p) = parts.get(&inst.part) else {
                continue;
            };
            let (u, v) = instance_pose(inner, inst, p).cage_to_part(x, y);
            if u < 0. || v < 0. || u >= p.dest_w as f64 || v >= p.dest_h as f64 {
                continue;
            }
            let ix = (u * p.img_w as f64 / p.dest_w as f64) as u32;
            let iy = (v * p.img_h as f64 / p.dest_h as f64) as u32;
            if p.rgba[((iy * p.img_w + ix) * 4 + 3) as usize] >= 32 {
                return Some(i);
            }
        }
    }
    None
}

pub fn lamps_full(cfg: &AssemblyConfig) -> bool {
    cfg.instances
        .iter()
        .filter(|v| v.part == "basking_lamp")
        .count()
        >= super::layout::MAX_LAMPS
}

// The existing ceiling offset is the stored suspension. Discount the clearance
// already needed to rotate the fixture without cutting through the glass.
pub fn suspension(pose: Pose, inner: InnerRect) -> f64 {
    let highest = corners(pose).iter().map(|p| p.1).fold(pose.top, f64::min);
    ((highest - inner.y as f64) / PX_PER_CM).clamp(0., 9.)
}

pub fn suspend(inst: &mut Instance, pose: Pose, inner: InnerRect, cm: f64) {
    let highest = corners(pose).iter().map(|p| p.1).fold(pose.top, f64::min);
    let lowest = corners(pose)
        .iter()
        .map(|p| p.1)
        .fold(pose.top + pose.sh, f64::max);
    let available = (inner.h as f64 - (lowest - highest)).max(0.);
    let length = (cm.clamp(0., 9.) * 2.).round() * PX_PER_CM / 2.;
    inst.y = canonical_offset(pose.top - highest + length.min(available));
}

// Keep subpixel round-off from creating different synced layouts on the two CPUs.
fn canonical_offset(px: f64) -> f64 {
    (px * 1_000_000.).round() / 1_000_000.
}

pub fn add(cfg: &mut AssemblyConfig, id: &str, parts: &PartCatalog) -> Option<usize> {
    let p = parts.get(id)?;
    if !catalog_id(id) || (id == "basking_lamp" && lamps_full(cfg)) {
        return None;
    }
    let group = Some(
        1 + cfg
            .instances
            .iter()
            .filter_map(|v| v.group)
            .max()
            .unwrap_or(0),
    );
    let mount = match id {
        "basking_lamp" => Mount::Ceiling,
        "uvb_tube" => Mount::Wall,
        _ => Mount::Floor,
    };
    let index = cfg.instances.len();
    let inst = Instance {
        watts: super::layout::DEFAULT_WATTS,
        beam_deg: super::layout::BEAM_DEFAULT,
        group,
        part: id.into(),
        mount,
        min_width_cm: 0,
        center_fraction: Some(0.5),
        flip_x: false,
        turtle_landing: match id {
            "shore_ramp" => Some(0.72),
            "basking_slate" => Some(0.30),
            _ => None,
        },
        x: 0.,
        y: match id {
            id if super::trails::is_rock(id) => 17.,
            "climbing_log" => 46.,
            "climbing_trunk" => 169.,
            "climbing_perch" => 165.,
            _ => 0.,
        },
        angle_deg: match id {
            "climbing_log" => -10.5,
            "climbing_trunk" => -90.,
            _ => 0.,
        },
        scale: 1.,
        h_anchor: HAnchor::Left,
        layer: if p.allow_back {
            Layer::Back
        } else {
            Layer::Front
        },
    };
    cfg.instances.push(inst.clone());
    if let Some(front) = facade(id).filter(|f| parts.contains_key(*f)) {
        cfg.instances.push(Instance {
            part: front.into(),
            layer: Layer::Front,
            ..inst
        });
    }
    Some(index)
}

pub fn corners(p: Pose) -> [(f64, f64); 4] {
    let w = p.sw / p.scale;
    let h = p.sh / p.scale;
    [(0., 0.), (w, 0.), (w, h), (0., h)].map(|(x, y)| p.part_to_cage(x, y))
}

/// Keep the transformed artwork inside the enclosure, retaining the bottom-center pivot.
pub fn transform(
    cfg: &mut AssemblyConfig,
    inner: InnerRect,
    parts: &PartCatalog,
    index: usize,
    point: Option<(f64, f64)>,
    scale: f64,
    angle: f64,
) -> bool {
    let original = &cfg.instances[index];
    let part = &parts[&original.part];
    let old = instance_pose(inner, original, part);
    let mut n = original.clone();
    n.scale = scale.clamp(0.5, 1.5);
    n.angle_deg = angle.clamp(-180., 180.);
    let pose = instance_pose(inner, &n, part);
    let points = corners(pose);
    let extents = |horizontal: bool| {
        let pivot = if horizontal {
            pose.left + pose.sw / 2.
        } else {
            pose.top + pose.sh
        };
        points
            .iter()
            .map(|&(x, y)| if horizontal { x - pivot } else { y - pivot })
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            })
    };
    let (x0, x1) = extents(true);
    let (y0, y1) = extents(false);
    let l = inner.x as f64 - x0;
    let r = (inner.x + inner.w) as f64 - x1;
    let mut t = inner.y as f64 - y0;
    if n.mount != Mount::Floor {
        t = t.max(inner.y as f64 + pose.sh);
    }
    let b = (inner.y + inner.h) as f64 - y1;
    if l > r || t > b {
        return false;
    }
    let (x, y) = point.unwrap_or((old.left + old.sw / 2., old.top + old.sh));
    let x = if n.mount == Mount::Wall {
        if x < (l + r) / 2. { l } else { r }
    } else {
        x.clamp(l, r)
    };
    let y = if n.mount == Mount::Ceiling && n.part == "basking_lamp" {
        (t + suspension(old, inner) * PX_PER_CM).min(b)
    } else if n.mount == Mount::Ceiling {
        t
    } else if super::trails::is_rock(&n.part) {
        // The pointer is at the bottom of the PNG, just below the visible base.
        let floor = (inner.y + inner.h) as f64 - ground(cfg, inner, parts, x - inner.x as f64);
        let base = floor + super::trails::ROCK_PADDING * n.scale;
        if (base - y.clamp(t, b)).abs() <= 18. {
            base.clamp(t, b)
        } else {
            y.clamp(t, b)
        }
    } else {
        y.clamp(t, b)
    };
    n.center_fraction = Some((x - inner.x as f64) / inner.w as f64);
    n.h_anchor = if n.mount == Mount::Wall && x == r {
        HAnchor::Right
    } else {
        HAnchor::Left
    };
    n.x = 0.;
    n.y = if n.mount == Mount::Floor {
        (inner.y + inner.h) as f64 - y
    } else {
        y - pose.sh - inner.y as f64
    };
    if n.mount == Mount::Ceiling && n.part == "basking_lamp" {
        n.y = canonical_offset(n.y);
    }
    for inst in cfg.instances.iter_mut().filter(|i| i.group == n.group) {
        inst.scale = n.scale;
        inst.angle_deg = n.angle_deg;
        inst.center_fraction = n.center_fraction;
        inst.x = n.x;
        inst.y = n.y;
        inst.h_anchor = n.h_anchor;
    }
    true
}

pub fn set_flipped(cfg: &mut AssemblyConfig, index: usize, flipped: bool) {
    let group = cfg.instances[index].group;
    for (i, inst) in cfg.instances.iter_mut().enumerate() {
        if i == index || (group.is_some() && inst.group == group) {
            inst.flip_x = flipped;
        }
    }
}

pub fn walk_changed(a: &AssemblyConfig, b: &AssemblyConfig, parts: &PartCatalog) -> bool {
    let solids = |cfg: &AssemblyConfig| {
        cfg.instances
            .iter()
            .filter(|i| parts.get(&i.part).is_some_and(|p| p.solid))
            .map(|i| {
                let mut inst = i.clone();
                inst.group = None;
                inst.turtle_landing = None;
                inst.beam_deg = super::layout::BEAM_DEFAULT;
                inst
            })
            .collect::<Vec<_>>()
    };
    a.bank != b.bank || a.substrate != b.substrate || solids(a) != solids(b)
}

pub fn ground(cfg: &AssemblyConfig, inner: InnerRect, parts: &PartCatalog, x: f64) -> f64 {
    let sand = cfg
        .substrate
        .as_ref()
        .and_then(|id| parts.get(id))
        .map_or(0, |p| p.dest_h);
    let Some(bank) = &cfg.bank else {
        return sand as f64;
    };
    bank.sand_px.unwrap_or(sand) as f64 + bank.height_at(x, inner.w as f64)
}

pub fn terrain(
    cfg: &mut AssemblyConfig,
    inner: InnerRect,
    parts: &PartCatalog,
    field: isize,
    cm: f64,
) {
    if field == 0 {
        cfg.water.depth_px = (cm * PX_PER_CM).round();
        return;
    }
    let old = cfg.clone();
    let Some(bank) = cfg.bank.as_mut() else {
        return;
    };
    match field {
        1 => bank.sand_px = Some((cm * PX_PER_CM).round() as u32),
        2 => {
            let width = bank.crest_fraction - bank.start_fraction;
            bank.start_fraction = (cm * PX_PER_CM / inner.w as f64).clamp(0., 1. - width);
            bank.crest_fraction = bank.start_fraction + width;
            cfg.water.span = Some([cfg.water.span.unwrap_or([0., 1.])[0], bank.crest_fraction]);
        }
        3 => bank.rise_px = (cm * PX_PER_CM).round() as u32,
        _ => return,
    }
    follow_ground(cfg, &old, inner, parts);
}

pub fn set_pool_side(cfg: &mut AssemblyConfig, inner: InnerRect, parts: &PartCatalog, right: bool) {
    let old = cfg.clone();
    let Some(bank) = cfg.bank.as_mut() else {
        return;
    };
    if bank.pool_on_right == right {
        return;
    }
    bank.pool_on_right = right;
    follow_ground(cfg, &old, inner, parts);
}

pub(super) fn follow_ground(
    cfg: &mut AssemblyConfig,
    old: &AssemblyConfig,
    inner: InnerRect,
    parts: &PartCatalog,
) {
    for (i, inst) in old
        .instances
        .iter()
        .enumerate()
        .filter(|(_, i)| i.mount == Mount::Floor)
    {
        if old.bank.as_ref().is_some_and(|b| b.linked(inst))
            || cfg.bank.as_ref().is_some_and(|b| b.linked(inst))
        {
            continue;
        }
        let Some(p) = parts.get(&inst.part) else {
            continue;
        };
        let pose = instance_pose(inner, inst, p);
        let center = pose.left + pose.sw / 2. - inner.x as f64;
        let old_h = ground(old, inner, parts, center);
        // Preset props can be partly embedded in the bank.
        if (inst.y - old_h).abs() < 30. {
            let offset = inst.y - old_h;
            cfg.instances[i].y = ground(cfg, inner, parts, center) + offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vivarium::{
        habitat::{Habitat, editor_foothold},
        inner_rect,
        layout::{LayoutLoader, assemble},
    };
    use std::rc::Rc;

    #[test]
    fn right_pool_round_trip_preserves_placements_and_routes() {
        let mut loader = LayoutLoader::preset(Habitat::Pond);
        let inner = inner_rect(habitat::logical_width(120), 416);
        let left = loader.cage(inner);
        let parts = &loader.parts;
        let original = loader.current.clone();
        let mut draft = original.clone();
        let count = || super::super::occupancy::WALK_BUILDS.with(|n| n.get());
        let before = count();
        set_pool_side(&mut draft, inner, parts, true);
        let preview = assemble(inner, &draft, parts, Some(&left), None);
        assert_eq!(count(), before);
        assert!(Rc::ptr_eq(&preview.occupancy, &left.occupancy));
        assert_eq!(preview.waterline, left.waterline);
        assert!(preview.water_bounds.start > left.water_bounds.start);
        for x in [12., 380., 650., 1100.] {
            assert!(
                (ground(&draft, inner, parts, x)
                    - ground(&original, inner, parts, inner.w as f64 - x))
                .abs()
                    < 1e-8
            );
        }
        let right = assemble(inner, &draft, parts, None, preview.bank.as_ref());
        assert_eq!(count(), before + 1);
        for (species, fraction) in [("pond_turtle", 0.70), ("bearded_dragon", 0.18)] {
            assert!(
                editor_foothold(
                    &right,
                    species,
                    inner.x as f64 + fraction * inner.w as f64,
                    Habitat::Pond
                )
                .is_some(),
                "{species}"
            );
        }
        let mut saved: AssemblyConfig = toml::from_str(&toml::to_string(&draft).unwrap()).unwrap();
        saved.clamp();
        assert_eq!(saved, draft);
        set_pool_side(&mut saved, inner, parts, false);
        assert_eq!(saved, original);
    }

    #[test]
    fn preview_keeps_walk_surfaces_and_apply_refreshes_only_geometry() {
        let mut loader = LayoutLoader::preset(Habitat::Pond);
        let inner = inner_rect(habitat::logical_width(120), 416);
        let builds = super::super::occupancy::WALK_BUILDS.with(|n| n.get());
        let old = loader.cage(inner);
        let parts = &loader.parts;
        let mut draft = loader.current.clone();
        prepare(&mut draft);
        terrain(&mut draft, inner, parts, 0, 9.6);
        let i = add(&mut draft, "fern", parts).unwrap();
        assert!(transform(
            &mut draft,
            inner,
            parts,
            i,
            Some((900., 290.)),
            0.82,
            -12.
        ));
        assert!(!walk_changed(&loader.current, &draft, parts));
        let preview = assemble(inner, &draft, parts, Some(&old), old.bank.as_ref());
        assert!(Rc::ptr_eq(&old.occupancy, &preview.occupancy));
        terrain(&mut draft, inner, parts, 1, 2.5);
        terrain(&mut draft, inner, parts, 2, 46.);
        terrain(&mut draft, inner, parts, 3, 8.9);
        let preview = assemble(inner, &draft, parts, Some(&old), None);
        assert!(Rc::ptr_eq(&old.occupancy, &preview.occupancy));
        assert!(walk_changed(&loader.current, &draft, parts));
        assert_eq!(
            super::super::occupancy::WALK_BUILDS.with(|n| n.get()),
            builds + 1
        );
        let committed = assemble(inner, &draft, parts, None, preview.bank.as_ref());
        assert_eq!(
            super::super::occupancy::WALK_BUILDS.with(|n| n.get()),
            builds + 2
        );
        assert!(!Rc::ptr_eq(&committed.occupancy, &old.occupancy));
        for (species, x) in [("bearded_dragon", 980.), ("pond_turtle", 390.)] {
            assert!(
                editor_foothold(&committed, species, x, Habitat::Pond).is_some(),
                "{species}"
            );
        }
        let mut flooded = committed.clone();
        flooded.waterline = inner.y as f64;
        assert!(editor_foothold(&flooded, "bearded_dragon", 980., Habitat::Pond).is_none());
        let mut drained = committed.clone();
        drained.waterline = (inner.y + inner.h) as f64;
        assert!(editor_foothold(&drained, "pond_turtle", 390., Habitat::Pond).is_none());
    }

    #[test]
    fn flipping_a_placement_mirrors_its_anchors_and_only_invalidates_solid_geometry() {
        let loader = LayoutLoader::preset(Habitat::Pond);
        let mut cfg = loader.current.clone();
        prepare(&mut cfg);
        let parts = &loader.parts;
        let inner = inner_rect(1280, 416);
        let ramp = cfg
            .instances
            .iter()
            .position(|i| i.part == "shore_ramp")
            .unwrap();
        let copy = add(&mut cfg, "shore_ramp", parts).unwrap();
        let original = cfg.clone();
        let before = assemble(inner, &original, parts, None, None);
        assert!(cfg.instances[ramp].flip_x);
        set_flipped(&mut cfg, ramp, false);
        let after = assemble(inner, &cfg, parts, None, before.bank.as_ref());
        let axis = instance_pose(inner, &cfg.instances[ramp], &parts["shore_ramp"]);
        assert!(
            (before.turtle_landings[0] + after.turtle_landings[0] - (2. * axis.left + axis.sw))
                .abs()
                < 1e-6
        );
        assert!(walk_changed(&original, &cfg, parts));
        set_flipped(&mut cfg, ramp, true);
        assert_eq!(cfg, original);
        assert!(!cfg.instances[copy].flip_x);

        let hide = add(&mut cfg, "cork_tunnel", parts).unwrap();
        let other = add(&mut cfg, "cork_tunnel", parts).unwrap();
        let original = cfg.clone();
        set_flipped(&mut cfg, hide + 1, true);
        assert!(cfg.instances[hide].flip_x && cfg.instances[hide + 1].flip_x);
        assert!(!cfg.instances[other].flip_x && !cfg.instances[other + 1].flip_x);
        let doors = |config: &AssemblyConfig| {
            assemble(inner, config, parts, Some(&before), before.bank.as_ref())
                .placed
                .iter()
                .find(|p| p.index == hide + 1 && p.shelter_door().is_some())
                .unwrap()
                .shelter_door()
                .unwrap()
        };
        let axis = instance_pose(inner, &cfg.instances[hide], &parts["cork_tunnel"]);
        let (old_x, old_y) = doors(&original);
        let (new_x, new_y) = doors(&cfg);
        assert!((old_x + new_x - (2. * axis.left + axis.sw)).abs() < 1e-6);
        assert_eq!(old_y, new_y);
        assert!(!walk_changed(&original, &cfg, parts));
        let saved: AssemblyConfig = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(saved, cfg);
    }

    #[test]
    fn duplicate_shelters_retain_independent_grouped_doors_after_reload() {
        let loader = LayoutLoader::preset(Habitat::Shelters);
        let mut draft = loader.current.clone();
        let parts = &loader.parts;
        let inner = inner_rect(1280, 416);
        prepare(&mut draft);
        let i = add(&mut draft, "cork_tunnel", parts).unwrap();
        assert!(transform(
            &mut draft,
            inner,
            parts,
            i,
            Some((655., 355.)),
            0.75,
            -18.
        ));
        let group = draft.instances[i].group;
        let mut saved: AssemblyConfig = toml::from_str(&toml::to_string(&draft).unwrap()).unwrap();
        prepare(&mut saved);
        let items: Vec<_> = saved
            .instances
            .iter()
            .filter(|v| v.group == group)
            .collect();
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(item.scale, 0.75);
            assert_eq!(item.angle_deg, -18.);
        }
        saved.instances.retain(|v| v.group != group);
        assert_eq!(
            saved
                .instances
                .iter()
                .filter(|i| i.part.starts_with("cork_tunnel"))
                .count(),
            2
        );
    }
}
