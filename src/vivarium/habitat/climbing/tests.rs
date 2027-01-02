mod rocks;

use super::*;
use crate::vivarium::{
    LayoutLoader, habitat::Habitat, inner_rect, personality::Traits, resolve_layout,
};
use rand::{SeedableRng, rngs::SmallRng};

const DRAGON: &str = "bearded_dragon";
const TURTLE: &str = "pond_turtle";
const GECKO: &str = "leopard_gecko";

#[test]
fn starter_has_two_levels_and_a_floor_under_the_sunny_branch() {
    let mut loader = LayoutLoader::preset(Habitat::Branches);
    for height in [480, 640, 960] {
        let cage = loader.cage(inner_rect(960, height));
        let g = &cage.trails;
        assert_eq!(g.perches.len(), 2);
        let high = g.perches[0];
        let low = g.perches[1];
        let at = g.point(high.center);
        let ground = Point(at.0, cage.occupancy.skyline_y(at.0).unwrap());
        assert!(ground.1 - at.1 > 145.);
        assert!(g.sun(&cage, at));
        assert!(!g.sun(&cage, ground));
        assert!(low.covered);
        assert!(!high.covered);
        let range = ground_range(&cage, DRAGON, 440.);
        for species in [DRAGON, TURTLE] {
            for wall in [true, false] {
                let paths = g.paths(species, range.clone(), wall);
                let path = paths.route(g, high.center);
                assert!(!path.is_empty(), "{species} {height} {g:?}");
                assert_eq!(
                    path.iter().any(|leg| leg.wall),
                    wall,
                    "{species} {height} {path:?}"
                );
                let down =
                    descent(&cage, species, high, &paths, &range).expect("clear lower landing");
                let fall = down.iter().find(|leg| leg.airborne()).unwrap();
                assert_eq!(Some(fall.end.1), cage.occupancy.skyline_y(fall.end.0));
                assert_eq!(
                    down.iter().any(|leg| leg.motion == Motion::Overturn),
                    species == TURTLE
                );
            }
        }
        let paths = g.all_paths(GECKO);
        assert!(paths.reaches(low.center));
        assert!(!paths.reaches(high.center));
    }
}

#[test]
fn spontaneous_climbs_finish_and_species_keep_their_own_poses() {
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 480));
    for species in [DRAGON, TURTLE, GECKO] {
        let mut r = Resident::default();
        let (mut x, mut y) = foothold(&cage, species, 490.).unwrap();
        let mut dir = Dir::Left;
        let mut rng = SmallRng::seed_from_u64(205);
        let mut seen = std::collections::HashSet::new();
        let mut finished = 0;
        let mut current = 0;
        for _ in 0..40000 {
            let riding = r.climb.is_some();
            r.tick(
                species,
                &cage,
                &mut x,
                &mut y,
                &mut dir,
                0.25,
                species != GECKO,
                &mut rng,
            );
            if r.climb.is_some() {
                current += 1;
                assert!(current < 450, "stuck on a branch");
                assert!(x.is_finite() && y.is_finite());
                seen.insert(r.sprite(dir, None).name.to_string());
            } else if riding {
                current = 0;
                finished += 1;
                assert!((cage.occupancy.skyline_y(x).unwrap() - y).abs() <= 1.);
            }
        }
        assert!(finished > 5, "{species} {finished} {seen:?}");
        assert_eq!(seen.contains("s-hang-wall-0"), species != GECKO);
        assert_eq!(
            seen.contains("s-jump"),
            species == DRAGON,
            "{species} {seen:?}"
        );
        assert_eq!(seen.contains("f-shocked"), species == TURTLE);
        assert_eq!(seen.contains("f-lie"), species == TURTLE);
    }
}

#[test]
fn a_disconnected_or_cramped_perch_does_not_offer_a_shortcut() {
    let loader = LayoutLoader::preset(Habitat::Branches);
    let mut draft = loader.current.clone();
    draft
        .instances
        .retain(|i| i.part != "climbing_log" && i.part != "climbing_trunk");
    let cage = resolve_layout(inner_rect(960, 480), &draft, &loader.parts);
    for species in [DRAGON, TURTLE, GECKO] {
        let paths = cage.trails.all_paths(species);
        assert!(cage.trails.perches.iter().all(|p| !paths.reaches(p.center)));
    }
    let cage = resolve_layout(inner_rect(960, 245), &loader.current, &loader.parts);
    assert!(
        !cage
            .trails
            .all_paths(DRAGON)
            .reaches(cage.trails.perches[0].center)
    );
}

#[test]
fn safe_return_survives_an_interrupted_visit_and_removing_all_branches() {
    let mut loader = LayoutLoader::preset(Habitat::Branches);
    let cage = loader.cage(inner_rect(960, 480));
    let point = cage.trails.point(cage.trails.perches[0].center);
    let (mut x, mut y) = (point.0, point.1);
    let mut r = Resident::default();
    let mut dir = Dir::Right;
    let mut rng = SmallRng::seed_from_u64(44);
    r.tick(DRAGON, &cage, &mut x, &mut y, &mut dir, 0.1, true, &mut rng);
    assert!(r.climb.is_some());
    let empty = LayoutLoader::preset(Habitat::Dry).cage(cage.inner);
    r.tick(
        DRAGON, &empty, &mut x, &mut y, &mut dir, 0.1, true, &mut rng,
    );
    assert!(r.climb.is_none());
    assert_eq!(Some(y), empty.occupancy.skyline_y(x));
}

#[test]
fn activity_increases_turtle_visits_without_overriding_breathing() {
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 480));
    let count = |activity| {
        let mut rng = SmallRng::seed_from_u64(42);
        let mut r = Resident {
            activity: Activity::Bask,
            ..Default::default()
        };
        r.effects = Traits::reference(TURTLE).effects(
            TURTLE,
            Traits {
                activity,
                ..Default::default()
            },
        );
        let trips = (0..500)
            .filter(|_| r.try_climb(TURTLE, &cage, 480., true, &mut rng))
            .count();
        r.activity = Activity::Breathe;
        assert!(!r.try_climb(TURTLE, &cage, 480., true, &mut rng));
        trips
    };
    assert!(count(0.2) > count(-0.2) + 60);
}

#[test]
fn a_blocked_drop_reverts_to_the_return_path() {
    let loader = LayoutLoader::preset(Habitat::Branches);
    let mut draft = loader.current.clone();
    draft.water.depth_px = 65.;
    draft.water.span = Some([0.85, 1.0]);
    let cage = resolve_layout(inner_rect(960, 480), &draft, &loader.parts);
    let range = ground_range(&cage, DRAGON, 480.);
    let paths = cage.trails.all_paths(DRAGON);
    let high = cage.trails.perches[0];
    assert!(paths.reaches(high.center));
    assert!(descent(&cage, DRAGON, high, &paths, &range).is_none());
}

#[test]
fn tall_template_offers_a_lower_perch_before_the_ground() {
    let loader = LayoutLoader::preset(Habitat::Branches);
    let draft = toml::from_str(Habitat::Branches.starter(60)).unwrap();
    let cage = resolve_layout(inner_rect(960, 640), &draft, &loader.parts);
    let g = &cage.trails;
    let paths = g.all_paths(DRAGON);
    assert_eq!(g.perches.len(), 3);
    let upper = g.perches[2];
    assert!(paths.reaches(upper.center));
    assert!(upper.covered);
    let lower = g.point(g.perches[1].center);
    let legs = descent(
        &cage,
        DRAGON,
        upper,
        &paths,
        &ground_range(&cage, DRAGON, 420.),
    )
    .unwrap();
    let jump = legs
        .iter()
        .find(|step| step.motion == Motion::Jump)
        .unwrap();
    assert!((jump.end.1 - lower.1).abs() < 2.);
    assert!(legs.iter().any(|step| step.end == lower));
    let last = legs.back().unwrap().end;
    assert_eq!(cage.occupancy.skyline_y(last.0), Some(last.1));
}

#[test]
fn drag_prefers_the_perch_under_the_pointer_and_preserves_the_floor() {
    use crate::vivarium::{
        Affiliation, VivariumConfig,
        transfer::{Destination, Transfer},
    };
    let cfg = VivariumConfig {
        logical_w: 960,
        logical_h: 480,
        ..Default::default()
    };
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 480));
    let mut drag = Transfer::new(1, Affiliation::Desktop, (0.5, 0.5));
    let p = cage.trails.point(cage.trails.perches[0].center);
    let floor = foothold(&cage, DRAGON, p.0).unwrap();
    for (species, y, expected) in [
        (DRAGON, p.1, (p.0, p.1)),
        (DRAGON, floor.1 - 8., floor),
        (GECKO, p.1, floor),
    ] {
        drag.update(&cfg, &cage, species, (p.0, y), true, p.0);
        assert_eq!(drag.destination, Destination::Cage(Some(expected)));
    }
}

#[test]
fn turning_over_keeps_the_landing_and_reverses_pixels_without_reversing_channels() {
    use crate::vivarium::sprites::CageSprites;
    let pixels = image::RgbaImage::from_raw(3, 1, (1..=12).collect()).unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let png = crate::pose_cache::Png::read(bytes.into_inner()).unwrap();
    let sprites = CageSprites::new([("f-lie".to_owned(), png)].into(), None);
    let (w, h, pixels, x, y) = sprites
        .cage_rgba("f-lie", false, 3, 1, AngleId::Overturned)
        .unwrap();
    assert_eq!((w, h, x, y), (3, 1, 1.5, 1.0));
    assert_eq!(pixels.as_ref(), [9, 10, 11, 12, 5, 6, 7, 8, 1, 2, 3, 4]);
}

#[test]
fn mirrored_and_reloaded_routes_keep_the_same_height_and_no_false_crossings() {
    let loader = LayoutLoader::preset(Habitat::Branches);
    let inner = inner_rect(960, 480);
    let original = resolve_layout(inner, &loader.current, &loader.parts);
    let mut draft = loader.current.clone();
    for part in &mut draft.instances {
        if part.h_anchor != crate::vivarium::HAnchor::Right {
            part.h_anchor = crate::vivarium::HAnchor::Right;
        } else {
            part.h_anchor = crate::vivarium::HAnchor::Left;
        }
        part.flip_x = !part.flip_x;
        part.angle_deg = -part.angle_deg;
    }
    let restored = toml::from_str(&toml::to_string_pretty(&draft).unwrap()).unwrap();
    let mirror = resolve_layout(inner, &restored, &loader.parts);
    for (a, b) in original.trails.perches.iter().zip(&mirror.trails.perches) {
        let p = original.trails.point(a.center);
        let q = mirror.trails.point(b.center);
        assert!((p.0 + q.0 - 960.).abs() < 0.1);
        assert!((p.1 - q.1).abs() < 0.1);
        assert!(mirror.trails.can_rest(*b, DRAGON));
    }
    // The log still overlaps this shelf in the picture, but has no socket there.
    let high = draft
        .instances
        .iter_mut()
        .find(|p| p.part == "climbing_perch")
        .unwrap();
    high.x -= 48.;
    let graph = resolve_layout(inner, &draft, &loader.parts).trails;
    assert!(!graph.can_rest(graph.perches[0], DRAGON));
}

#[test]
fn overhead_lamp_blocks_the_wall_but_leaves_the_sloping_log() {
    let loader = LayoutLoader::preset(Habitat::Branches);
    let mut layout = loader.current.clone();
    layout
        .instances
        .iter_mut()
        .find(|p| p.part == "basking_lamp")
        .unwrap()
        .x = 505.;
    let cage = resolve_layout(inner_rect(960, 480), &layout, &loader.parts);
    let graph = &cage.trails;
    let paths = graph.paths(DRAGON, ground_range(&cage, DRAGON, 480.), true);
    let path = paths.route(graph, graph.perches[0].center);
    assert!(!path.is_empty());
    assert!(!path.iter().any(|s| s.wall));
}

#[test]
fn turtle_trunk_contact_survives_the_middle_socket_and_both_cage_scales() {
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 480));
    let mut r = Resident::default();
    r.turtle_motion(true);
    r.distance_driven = true;
    let (mut x, mut y) = foothold(&cage, TURTLE, 490.).unwrap();
    let mut dir = Dir::Left;
    let mut rng = SmallRng::seed_from_u64(205);
    let mut seen = std::collections::HashSet::new();
    let mut grip_runs = 0;
    let mut last = false;
    for _ in 0..80000 {
        r.tick(TURTLE, &cage, &mut x, &mut y, &mut dir, 0.1, true, &mut rng);
        let sprite = r.sprite(dir, None);
        let gripping = r.grip_x(416, false).is_some();
        if gripping {
            if !last {
                grip_runs += 1;
            }
            assert!(sprite.name.starts_with("s-hang-"));
            let bottom = r.drawing_foot(&cage, x, y, dir, 0.);
            assert!(bottom.is_finite());
            for scale in [1., 2.5] {
                let width = (416. * scale) as u32;
                let left = r.grip_x(width, false).unwrap();
                let right = r.grip_x(width, true).unwrap();
                assert!((left + right - width as f64).abs() < 0.001);
            }
            seen.insert(sprite.name);
        }
        last = gripping;
        if seen.len() == 29 && grip_runs > 2 {
            break;
        }
    }
    assert_eq!(seen.len(), 29, "Trunk frames: {seen:?}");
    assert!(grip_runs > 2);
}

#[test]
fn dragon_can_mount_rest_and_return_on_the_existing_trunk() {
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 480));
    let mut r = Resident::default();
    r.dragon_motion(true);
    r.distance_driven = true;
    let (mut x, mut y) = foothold(&cage, DRAGON, 490.).unwrap();
    let mut dir = Dir::Left;
    let mut rng = SmallRng::seed_from_u64(216);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..40000 {
        r.tick(DRAGON, &cage, &mut x, &mut y, &mut dir, 0.1, true, &mut rng);
        if let Some(left) = r.grip_x(512, false) {
            let sprite = r.sprite(dir, None);
            assert!((left + r.grip_x(512,true).unwrap() - 512.).abs() < 0.001);
            assert!(r.drawing_foot(&cage,x,y,dir,0.).is_finite());
            seen.insert(sprite.name);
        }
        if seen.contains("s-hang-exit-0") && seen.contains("s-hang-entry-0") {
            break;
        }
    }
    for name in ["s-hang-plant","s-hang-hook","s-hang-entry-0","s-hang-pull","s-hang-sweep","s-hang-exit-0"] {
        assert!(seen.contains(name), "Missing {name} in {seen:?}");
    }
}

#[test]
fn grip_time_survives_a_route_socket_at_every_rate() {
    let cage = LayoutLoader::preset(Habitat::Branches).cage(inner_rect(960, 640));
    for (species, height, ascent, descent) in [
        (DRAGON, 164., 145., 148.),
        (DRAGON, 246., 403., 406.),
        (TURTLE, 164., 193., 125.),
        (TURTLE, 246., 345., 264.),
    ] {
        for rate in [10, 15, 30, 60] {
            let dt = 1. / rate as f64;
            let foot = Point(400., 480.);
            let lip = Point(400., 480. - height);
            let mid = foot.between(lip, 0.5);
            for (start, end, ticks) in [(foot, lip, ascent), (lip, foot, descent)] {
                for split in [false, true] {
                    let mut legs = VecDeque::new();
                    if split {
                        legs.push_back(Leg::walk(start, mid, true));
                        legs.push_back(Leg::walk(mid, end, true));
                    } else {
                        legs.push_back(Leg::walk(start, end, true));
                    }
                    legs.push_back(Leg::hold(end, Motion::Pause { sunny: false }, 1.));
                    let mut r = Resident::default();
                    r.dragon_motion(species == DRAGON);
                    r.turtle_motion(species == TURTLE);
                    r.climb = Some(Trip::new(&cage.trails, species, legs, start));
                    let (mut x, mut y) = (start.0, start.1);
                    let mut facing = Dir::Left;
                    let mut seconds = 0.;
                    loop {
                        let previous = y;
                        r.advance_climb(species, &cage, &mut x, &mut y, &mut facing, dt, true);
                        seconds += dt;
                        assert!((y - previous) * (end.1 - start.1) >= 0.);
                        if r.grip_x(416, false).is_none() {
                            break;
                        }
                        assert!(seconds <= ticks / 60. + dt);
                    }
                    assert_eq!(y, end.1);
                    assert!((seconds - ticks / 60.).abs() < dt + 1e-7,
                        "{species} {height} {rate} Hz, split={split}: {seconds}s for {ticks} ticks");
                }
            }
        }
    }
}
