use super::*;
use crate::vivarium::{
    self, LayoutLoader, LookConfig, cycle::Cycle, damage::Rect, habitat::Habitat, inner_rect,
};

fn screen(w: u32, h: u32) -> Display {
    Display {
        id: "external".into(),
        label: String::new(),
        origin: (-1920., -40.),
        size: (w, h),
        work: [0, 0, w, h],
        dpi: 1.,
    }
}

fn config(width: u32) -> VivariumConfig {
    VivariumConfig {
        logical_w: vivarium::habitat::logical_width(width),
        logical_h: 480,
        ..Default::default()
    }
}

#[test]
fn fits_the_bottom_center_without_clipping_or_glass_zoom_limits() {
    let d = screen(1920, 1080);
    let wide = d.fit(&config(120));
    assert_eq!((wide.offset, wide.size), ((0, 360), (1920, 720)));
    let narrow = d.fit(&config(60));
    assert_eq!((narrow.offset, narrow.size), ((240, 0), (1440, 1080)));
    assert!(narrow.scale > vivarium::MAX_ZOOM);
    assert_eq!(screen(1920, 720).fit(&config(120)).offset, (0, 0));
    for (w, h) in [
        (1920, 1200),
        (5120, 1440),
        (1080, 2340),
        (1024, 768),
        (3840, 2160),
    ] {
        for width in [45, 60, 90, 120] {
            for dpi in [1., 1.5, 2.] {
                let mut d = screen(w, h);
                d.dpi = dpi;
                d.work = [35, 23, w - 49, h - 87];
                let mut c = config(width);
                let fit = d.fit(&c);
                c.display_scale = fit.scale / dpi;
                c.backing_scale = dpi;
                assert_eq!(c.pixel_size(), fit.size);
                assert_eq!(fit.offset.1 + fit.size.1, h - 64);
                assert!(fit.offset.0 >= 35 && fit.offset.0 + fit.size.0 <= w - 14);
                assert!(fit.size.0 == w - 49 || fit.size.1 == h - 87);
            }
        }
    }
}

#[test]
fn input_excludes_scenery_and_round_trips_through_editor_and_zoom() {
    let mut cfg = config(60);
    cfg.z_order = ZOrder::Front;
    let mut mode = Mode {
        selected: Some("external".into()),
        ..Default::default()
    };
    let ordinary = (15., 40.);
    let monitors = || vec![screen(1920, 1080)];
    assert_eq!(
        mode.refresh(&mut cfg, ordinary, monitors),
        Some((-1920., -40.))
    );
    assert_eq!(cfg.z_order, ZOrder::Desktop);
    assert_eq!(mode.local((260, 35)), (20, 35));
    assert_eq!(mode.project(&cfg, 0., 0.), (0.125, 0.));
    assert_eq!(mode.project(&cfg, 320., 240.), (0.5, 0.5));
    for (x, y, inside) in [
        (239, 400, false),
        (240, 0, true),
        (1679, 1079, true),
        (1680, 480, false),
    ] {
        assert_eq!(mode.contains(mode.local((x, y))), inside);
    }
    assert_eq!(mode.refresh(&mut cfg, (-1920., -40.), monitors), None);
    assert_eq!(mode.suspend(&mut cfg), Some(ordinary));
    assert_eq!(cfg.z_order, ZOrder::Front);
    assert_eq!(cfg.display_scale, 0.5);
    assert_eq!(mode.selected(), Some("external"));
    mode.refresh(&mut cfg, ordinary, monitors);
    cfg.logical_w = 1280;
    mode.refresh(&mut cfg, (-1920., -40.), monitors);
    assert_eq!(mode.local((70, 360)), (70, 0));
    assert!(!mode.contains(mode.local((70, 359))));
    mode.queue(Some(2.), Some(ZOrder::Normal));
    mode.queue(Some(0.75), None);
    assert!(!mode.apply_pending(&mut cfg));
    assert_eq!(cfg.z_order, ZOrder::Desktop);
    mode.selected = None;
    assert_eq!(
        mode.refresh(&mut cfg, (-1920., -40.), monitors),
        Some(ordinary)
    );
    assert_eq!(cfg.display_scale, 0.75);
    assert_eq!(cfg.z_order, ZOrder::Normal);
    mode.queue(Some(2.), Some(ZOrder::Front));
    mode.queue(Some(0.75), Some(ZOrder::Normal));
    assert!(!mode.apply_pending(&mut cfg));
    assert!(!mode.active());
}

#[test]
fn decoration_is_visual_only_on_both_shores() {
    let mut cfg = config(60);
    let fit = screen(960, 540).fit(&cfg);
    cfg.display_scale = fit.scale;
    for habitat in [Habitat::Dry, Habitat::Pond, Habitat::Shelters] {
        for right in [false, true] {
            let mut loader = LayoutLoader::preset(habitat);
            if let Some(bank) = loader.current.bank.as_mut() {
                bank.pool_on_right = right;
            }
            let before = loader.current.clone();
            let inner = inner_rect(cfg.logical_w, cfg.logical_h);
            let cage = loader.cage(inner);
            let (mut back, scenery) =
                Scenery::bake(&cfg, Some(fit), &LookConfig::default(), &cage, &loader);
            assert!(scenery.glass().is_none());
            assert_eq!(back.rgba[3], 0);
            let i = ((back.w * 40 + 10) * 4) as usize;
            back.rgba[i..i + 4].copy_from_slice(&[2, 4, 5, 255]);
            scenery.expand(&mut back, &Cycle::default());
            assert_eq!((back.w, back.h), fit.screen);
            let pixel = |x: u32, y: u32| &back.rgba[((y * back.w + x) * 4) as usize..][..4];
            assert_eq!(pixel(130, 40), &[2, 4, 5, 255]);
            assert_eq!(pixel(0, 0)[3], 0);
            assert!(pixel(1, 539)[3] > 200 && pixel(958, 539)[3] > 200);
            if habitat == Habitat::Pond {
                let shore = if right { 958 } else { 1 };
                let wet = pixel(shore, 485)[3];
                assert!(wet > 0);
                assert!(pixel(959 - shore, 485)[3] > 200);
            }
            assert_eq!(loader.current, before);
            assert!(std::rc::Rc::ptr_eq(&loader.cage(inner), &cage));
        }
    }
}

#[test]
fn night_grades_the_entire_picture_once_and_preserves_alpha() {
    let mut cfg = config(60);
    let fit = screen(960, 540).fit(&cfg);
    cfg.display_scale = fit.scale;
    cfg.back.kind = vivarium::BackKind::Image;
    cfg.back.image = "hubei_pond".into();
    cfg.back.opacity = 0.75;
    let mut loader = LayoutLoader::preset(Habitat::Pond);
    let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
    let (back, mut scene) = Scenery::bake(&cfg, Some(fit), &LookConfig::default(), &cage, &loader);
    let mut whole = back.clone();
    scene.expand(&mut whole, &Cycle::default());
    assert!((185..=195).contains(&whole.rgba[3]));
    let mut night = Cycle::default();
    assert!(night.select(&cfg, (back.w as i32 - 50, 33)));
    assert!(night.update(&cfg, false, false));
    assert!(!night.lamps_on());
    let bounds = Rect::full(&whole);
    night.finish(&mut whole, bounds);
    let mut frame = back.clone();
    let mut regions = [Rect::full(&frame)];
    night.finish(&mut frame, regions[0]);
    let result = scene.update(&mut frame, &night, &mut regions);
    assert!(result.rgba == whole.rgba);
    assert_eq!(regions, [bounds]);
}

#[test]
fn cached_wallpaper_matches_full_composition_across_lighting_and_motion() {
    use crate::drag_light::DragLight;
    use vivarium::{
        damage::changes,
        drag::{Presented, ResidentPose},
    };
    let look = LookConfig::default();
    for (habitat, right, size) in [
        (Habitat::Pond, false, (800, 480)),
        (Habitat::Pond, true, (480, 800)),
        (Habitat::Shelters, false, (640, 480)),
        (Habitat::Dry, false, (825, 519)),
        (Habitat::Branches, false, (960, 600)),
    ] {
        let mut cfg = config(if habitat == Habitat::Branches {90} else {60});
        let mut display = screen(size.0, size.1);
        if habitat == Habitat::Dry {
            display.work = [7, 9, 808, 483];
        }
        let fit = display.fit(&cfg);
        cfg.display_scale = fit.scale;
        let mut loader = LayoutLoader::preset(habitat);
        if let Some(bank) = &mut loader.current.bank {
            bank.pool_on_right = right;
        }
        let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
        let (mut back, mut scene) = Scenery::bake(&cfg, Some(fit), &look, &cage, &loader);
        let (_, reference) = Scenery::bake(&cfg, Some(fit), &look, &cage, &loader);
        let Scenery::Wallpaper {
            canvas, exterior, ..
        } = &scene
        else {
            unreachable!()
        };
        assert_eq!(exterior.len(), canvas.rgba.len() - back.rgba.len());
        let address = canvas.rgba.as_ptr();
        let (mut frame, shelter, front) =
            vivarium::bake_prop_layers(&cfg, &cage, &loader.parts, true);
        vivarium::over_layer(&mut back, &frame);
        let scale = (
            back.w as f64 / cfg.logical_w as f64,
            back.h as f64 / cfg.logical_h as f64,
        );
        let day = Cycle::default();
        let mut night = Cycle::default();
        assert!(night.select(&cfg, (back.w as i32 - 50, 33)));
        assert!(night.update(&cfg, false, false));
        let mut pet = ResidentPose {
            id: 1,
            x: 0,
            y: 0,
            w: 21,
            h: 15,
            rgba: [70, 190, 100, 205].repeat(21 * 15).into(),
            behind: true,
            pivot: (10., 15.),
            foot_x: 10.,
        };
        let edge = (back.w as i32 - 8, back.h as i32 - 5);
        let water = (
            (cage.water_bounds.start * scale.0) as i32 + 4,
            (cage.waterline * scale.1) as i32 - 6,
        );
        // Clips at opposite corners, a crossing, a stationary pose, then an exit.
        for cycle in [&day, &night, &night, &day] {
            let mut old = None;
            for (i, pos) in [
                None,
                Some((-5, -3)),
                Some(edge),
                Some(water),
                Some(water),
                None,
                None,
            ]
            .into_iter()
            .enumerate()
            {
                let poses: Vec<_> = pos
                    .into_iter()
                    .map(|(x, y)| {
                        (pet.x, pet.y) = (x, y);
                        pet.clone()
                    })
                    .collect();
                let mates: Vec<_> = poses.iter().map(ResidentPose::blit).collect();
                let mut areas = changes(old.as_ref(), &poses, &cage, &back, scale);
                let paint = |target: &mut vivarium::Framebuffer, clip| {
                    vivarium::compose_into(
                        target,
                        &cfg,
                        &look,
                        &back,
                        None,
                        shelter.as_ref(),
                        front.as_ref(),
                        &cage,
                        &mates,
                        i as f64 * 0.37,
                        DragLight::Off,
                        clip,
                    );
                    cycle.finish(target, clip);
                };
                for &area in &areas {
                    paint(&mut frame, area);
                }
                let mut expected = back.clone();
                paint(&mut expected, Rect::full(&back));
                reference.expand(&mut expected, cycle);
                let local = areas.clone();
                let output = scene.update(&mut frame, cycle, &mut areas);
                assert_eq!(output.rgba.as_ptr(), address);
                assert!(output.rgba == expected.rgba, "{habitat:?} frame {i}");
                if i == 0 {
                    assert_eq!(areas, [Rect::full(output)]);
                } else {
                    for (src, dst) in local.iter().zip(&areas) {
                        assert_eq!(
                            (dst.left, dst.top),
                            (src.left + fit.offset.0, src.top + fit.offset.1)
                        );
                        assert_eq!(
                            (dst.right, dst.bottom),
                            (src.right + fit.offset.0, src.bottom + fit.offset.1)
                        );
                    }
                }
                old = Some(Presented {
                    origin: (0, 0),
                    light: DragLight::Off,
                    poses,
                });
            }
        }
    }
}

#[test]
fn glass_preserves_the_frame_and_damage_coordinates() {
    let cfg = config(60);
    let mut loader = LayoutLoader::preset(Habitat::Dry);
    let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
    let (mut frame, mut scene) = Scenery::bake(&cfg, None, &LookConfig::default(), &cage, &loader);
    let address = frame.rgba.as_ptr();
    let local = [Rect {
        left: 4,
        top: 5,
        right: 12,
        bottom: 17,
    }];
    let mut areas = local;
    let output = scene.update(&mut frame, &Cycle::default(), &mut areas);
    assert_eq!(output.rgba.as_ptr(), address);
    assert_eq!(areas, local);
}

#[test]
fn extra_room_adds_boundary_plants_only_when_they_fit() {
    let cfg = config(60);
    let mut loader = LayoutLoader::preset(Habitat::Dry);
    let cage = loader.cage(inner_rect(cfg.logical_w, cfg.logical_h));
    for margin in [0, 10, 120] {
        let fit = screen(640 + 2 * margin, 480).fit(&cfg);
        let (mut back, scene) =
            Scenery::bake(&cfg, Some(fit), &LookConfig::default(), &cage, &loader);
        scene.expand(&mut back, &Cycle::default());
        let plant =
            |x: u32| (300..420).any(|y| back.rgba[((y * back.w + x) * 4 + 3) as usize] > 150);
        let edge = margin + vivarium::inner_rect(640, 480).x;
        assert_eq!((0..edge).any(plant), margin == 120);
        assert_eq!((back.w - edge..back.w).any(plant), margin == 120);
    }
    let fit = screen(640, 1150).fit(&cfg);
    let (_, scene) = Scenery::bake(&cfg, Some(fit), &LookConfig::default(), &cage, &loader);
    let Scenery::Wallpaper { canvas, .. } = scene else {
        unreachable!()
    };
    let wires = canvas.rgba[..640 * 4]
        .chunks_exact(4)
        .filter(|p| p[3] > 0)
        .count();
    assert!((2..20).contains(&wires));
}

#[test]
fn named_and_anonymous_pets_keep_their_traits_across_cage_and_desktop_visits() {
    use crate::anim_trigger::{BehaviorEngine, builtins};
    use crate::behavior::Dir;
    use crate::vivarium::{
        Affiliation,
        habitat::Resident,
        personality::Traits,
        transfer::{Destination, Transfer},
    };
    use rand::{SeedableRng, rngs::SmallRng};

    let pets: crate::user_config::UserConfig = toml::from_str(r#"
        [pets]
        leopard_gecko = [
            {id="kai", name="Kai", activity_offset=9, curiosity_offset=-4, boldness_offset=12, agility_offset=3}
        ]
    "#).unwrap();
    let species = "leopard_gecko";
    let named = pets.next_spawn(species, &[]);
    let anonymous = pets.next_spawn(species, &["kai"]);
    assert_eq!(named.individual.activity, 0.09);
    assert!(anonymous.profile_id.is_none());

    for pet in [named, anonymous] {
        let engine = BehaviorEngine::for_pet(&pet, builtins(species), &Default::default());
        let expected = Traits::reference(species).effects(species, pet.individual);
        let mut rng = SmallRng::seed_from_u64(27);
        let mut facing = Dir::Left;
        for width in [90, 120] {
            let mut cfg = config(width);
            let cage = LayoutLoader::preset(Habitat::Shelters)
                .cage(inner_rect(cfg.logical_w, cfg.logical_h));
            let mut carry = Transfer::new(1, Affiliation::Desktop, (0.5, 0.5));
            carry.update(&cfg, &cage, species, (440., 250.), true, 440.);
            let Destination::Cage(Some((mut x, mut y))) = carry.destination else {
                panic!("Expected a reachable foothold")
            };
            let mut resident = Resident::default();
            let mut mode = Mode::default();
            for wallpaper in [false, true, false] {
                mode.selected = wallpaper.then(|| "external".into());
                mode.refresh(&mut cfg, (0., 0.), || vec![screen(1920, 1080)]);
                assert_eq!(mode.active(), wallpaper);
                resident.effects = engine.vivarium_effects();
                resident.tick(
                    species,
                    &cage,
                    &mut x,
                    &mut y,
                    &mut facing,
                    0.1,
                    true,
                    &mut rng,
                );
                assert_eq!(resident.effects, expected);
            }
            let mut carry = Transfer::new(1, Affiliation::Vivarium, (0.5, 0.5));
            carry.update(&cfg, &cage, species, (-50., 250.), true, x);
            assert_eq!(carry.destination, Destination::Desktop);
            let p = engine.personality();
            assert_eq!(p.restlessness, 0.70 + pet.individual.activity);
            assert_eq!(p.curiosity, 0.75 + pet.individual.curiosity);
            assert_eq!(p.agility, 0.60 + pet.individual.agility);
        }
    }
}
