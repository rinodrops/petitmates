use super::*;
use crate::vivarium::{
    AssemblyConfig, PartCatalog, VivariumConfig, bake_prop_layers, edit, editor, layout, wallpaper,
};

const ROCKS: [&str; 2] = ["sandstone_cliff", "slate_outcrop"];

fn parts() -> PartCatalog {
    layout::load_parts(|id| {
        ROCKS.contains(&id) || matches!(id, "level_sand" | "basking_lamp" | "climbing_perch")
    })
}

fn bare() -> AssemblyConfig {
    let mut cfg: AssemblyConfig = toml::from_str(Habitat::Branches.builtin()).unwrap();
    cfg.instances.clear();
    cfg
}

#[test]
fn both_rocks_leave_the_floor_open_and_offer_a_sunny_round_trip() {
    let parts = parts();
    for (height, scale, flip) in [(480, 1., false), (640, 1.5, true)] {
        let inner = inner_rect(960, height);
        let floor = resolve_layout(inner, &bare(), &parts);
        for id in ROCKS {
            let mut cfg = bare();
            let i = edit::add(&mut cfg, id, &parts).unwrap();
            let base = (480., (inner.y + inner.h) as f64);
            assert!(edit::transform(
                &mut cfg,
                inner,
                &parts,
                i,
                Some(base),
                scale,
                0.
            ));
            edit::set_flipped(&mut cfg, i, flip);
            let lamp = edit::add(&mut cfg, "basking_lamp", &parts).unwrap();
            let saved = toml::to_string(&cfg).unwrap();
            let cage = resolve_layout(inner, &toml::from_str(&saved).unwrap(), &parts);
            let g = &cage.trails;
            let [shelf] = g.perches[..] else {
                panic!("missing {id} shelf at {scale}")
            };
            let center = g.point(shelf.center);
            assert!(g.sun(&cage, center));
            assert!(!g.can_rest(shelf, GECKO));
            for species in [DRAGON, TURTLE, GECKO] {
                assert_eq!(
                    ground_range(&cage, species, 480.),
                    ground_range(&floor, species, 480.)
                );
            }
            for x in 240..720 {
                assert_eq!(
                    cage.occupancy.skyline_y(x as f64),
                    floor.occupancy.skyline_y(x as f64)
                );
            }
            for species in [DRAGON, TURTLE] {
                assert!(g.can_rest(shelf, species));
                let path = g
                    .paths(species, ground_range(&cage, species, 480.), true)
                    .route(g, shelf.center);
                let [foot, lip, rest] = path[..] else {
                    panic!("{path:?}")
                };
                assert!(lip.wall && !rest.wall);
                assert_eq!(foot.end.0, lip.end.0);
                assert_eq!(rest.end.1, lip.end.1);
                assert_eq!(flip, lip.end.0 < rest.end.0);
                assert_eq!(Some(foot.end.1), cage.occupancy.skyline_y(foot.end.0));
                let mut back = VecDeque::new();
                exit(&path, &mut back);
                assert_eq!(back[0].end, lip.end);
                assert_eq!(back[1].motion, Motion::Grip);
                assert_eq!(back[1].end, foot.end);
            }
            cfg.instances[lamp].watts = 0;
            let unlit = resolve_layout(inner, &cfg, &parts);
            assert!(!unlit.trails.sun(&unlit, center));
        }
    }
}

#[test]
fn reject_unsupported_rocks_and_check_each_species_clearance() {
    let parts = parts();
    for id in ROCKS {
        let mut cfg = bare();
        let i = edit::add(&mut cfg, id, &parts).unwrap();
        let lamp = edit::add(&mut cfg, "basking_lamp", &parts).unwrap();
        let can_use = |cfg: &AssemblyConfig, height, species| {
            let cage = resolve_layout(inner_rect(960, height), cfg, &parts);
            cage.trails
                .perches
                .iter()
                .any(|&p| cage.trails.can_rest(p, species))
        };
        assert!(can_use(&cfg, 480, DRAGON));
        for (offset, scale, tilt, water, height, drop) in [
            (55., 1., 0., 0., 480, 0.),
            (17., 0.5, 0., 0., 480, 0.),
            (17., 1., 16., 0., 480, 0.),
            (17., 1., 0., 40., 480, 0.),
            (17., 1., 0., 0., 255, 0.),
            (17., 1., 0., 0., 400, 92.),
        ] {
            let mut bad = cfg.clone();
            bad.instances[i].y = offset;
            bad.instances[i].scale = scale;
            bad.instances[i].angle_deg = tilt;
            bad.instances[lamp].y = drop;
            bad.water.depth_px = water;
            for species in [DRAGON, TURTLE, GECKO] {
                assert!(!can_use(&bad, height, species), "{species} {bad:?}");
            }
        }
        cfg.instances[i].scale = 0.8;
        assert!(can_use(&cfg, 480, TURTLE));
        assert!(!can_use(&cfg, 480, DRAGON));
    }
}

#[test]
fn a_branch_snaps_to_the_shelf_in_either_placement_order() {
    let parts = parts();
    let inner = inner_rect(1280, 480);
    for id in ROCKS {
        let mut cfg = bare();
        let rock = edit::add(&mut cfg, id, &parts).unwrap();
        let cage = resolve_layout(inner, &cfg, &parts);
        let g = &cage.trails;
        let tip = g.point(g.perches[0].ends[0]);
        let branch = edit::add(&mut cfg, "climbing_perch", &parts).unwrap();
        let at = (tip.0 - 130., tip.1 + 12.);
        assert!(edit::transform(
            &mut cfg,
            inner,
            &parts,
            branch,
            Some(at),
            1.,
            0.
        ));
        for _ in 0..2 {
            let cage = resolve_layout(inner, &cfg, &parts);
            let g = &cage.trails;
            let [shelf, branch] = g.perches[..] else {
                panic!("missing perches")
            };
            assert_eq!(shelf.ends[0], branch.ends[1]);
            assert_eq!(g.point(shelf.ends[0]), tip);
            assert!(g.can_rest(branch, DRAGON));
            assert!(
                g.all_paths(DRAGON)
                    .route(g, branch.center)
                    .iter()
                    .any(|s| s.wall)
            );
            cfg.instances.reverse();
        }
        cfg.instances[rock].y += 45.;
        let cage = resolve_layout(inner, &cfg, &parts);
        assert!(
            cage.trails
                .perches
                .iter()
                .all(|p| !cage.trails.can_rest(*p, DRAGON))
        );
    }
}

#[test]
fn both_paintings_support_claws_and_draw_behind_pets_at_window_and_wallpaper_scales() {
    let parts = parts();
    let mut cfg = bare();
    for (id, fraction) in ROCKS.into_iter().zip([0.28, 0.72]) {
        let i = edit::add(&mut cfg, id, &parts).unwrap();
        cfg.instances[i].center_fraction = Some(fraction);
        assert!(editor::prop_name(id, &parts[id], true).starts_with("登れる"));
    }
    let cage = resolve_layout(inner_rect(960, 480), &cfg, &parts);
    assert_eq!(cage.trails.perches.len(), 2);
    let mut view = VivariumConfig {
        logical_w: 960,
        logical_h: 480,
        ..Default::default()
    };
    let display = wallpaper::Display {
        id: "test".into(),
        label: "test".into(),
        origin: (0., 0.),
        size: (2048, 1280),
        work: [0, 48, 2048, 1200],
        dpi: 2.,
    };
    let fit = display.fit(&view);
    for width in [960, fit.size.0] {
        view.display_scale = width as f64 / 960.;
        let (back, front, _) = bake_prop_layers(&view, &cage, &parts, false);
        assert!(front.is_none());
        let scale = back.w as f64 / 960.;
        for shelf in &cage.trails.perches {
            let lip = cage.trails.point(shelf.ends[1]);
            // The widest locked claw is 61.4 logical pixels from the grip line.
            for dx in [-62., 62.] {
                for dy in 0..158 {
                    let x = ((lip.0 + dx) * scale) as u32;
                    let y = ((lip.1 + dy as f64) * scale) as u32;
                    assert!(
                        back.rgba[((y * back.w + x) * 4 + 3) as usize] > 200,
                        "{lip:?} {dx} {dy}"
                    );
                }
            }
        }
    }
}

#[test]
fn visits_turn_inward_and_back_down_to_dry_ground() {
    let parts = parts();
    for (id, flipped) in ROCKS.into_iter().zip([false, true]) {
        let mut cfg = bare();
        let i = edit::add(&mut cfg, id, &parts).unwrap();
        cfg.instances[i].flip_x = flipped;
        edit::add(&mut cfg, "basking_lamp", &parts).unwrap();
        let cage = resolve_layout(inner_rect(960, 480), &cfg, &parts);
        for species in [DRAGON, TURTLE] {
            let mut r = Resident::default();
            r.turtle_motion(species == TURTLE);
            r.distance_driven = true;
            r.activity = Activity::Bask;
            let mut rng = SmallRng::seed_from_u64(217);
            let mut facing = if flipped { Dir::Left } else { Dir::Right };
            let mut x = if flipped { 680. } else { 280. };
            let mut y = cage.occupancy.skyline_y(x).unwrap();
            // Choose a return by the same face instead of an optional jump or slip.
            for _ in 0..64 {
                if r.try_climb(species, &cage, x, true, &mut rng)
                    && !r
                        .climb
                        .as_ref()
                        .unwrap()
                        .legs
                        .iter()
                        .any(|leg| leg.airborne())
                {
                    break;
                }
            }
            let mut states = vec![];
            for _ in 0..5000 {
                let Some(trip) = &r.climb else { break };
                let leg = trip.legs[0];
                if leg.motion == Motion::Grip {
                    assert_eq!(facing == Dir::Right, flipped);
                }
                if states.last() != Some(&leg.motion) {
                    states.push(leg.motion);
                }
                r.advance_climb(species, &cage, &mut x, &mut y, &mut facing, 1. / 60., true);
            }
            assert!(r.climb.is_none());
            assert_eq!(Some(y), cage.occupancy.skyline_y(x));
            assert!(
                matches!(
                    states.as_slice(),
                    [
                        Motion::Approach,
                        Motion::Grip,
                        Motion::Walk(_),
                        Motion::Pause { sunny: true },
                        Motion::Walk(_),
                        Motion::Grip
                    ]
                ),
                "{species}: {states:?}"
            );
        }
    }
}
