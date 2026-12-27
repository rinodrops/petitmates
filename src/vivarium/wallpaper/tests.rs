use super::*;
use crate::vivarium::{self, LayoutLoader, LookConfig, cycle::Cycle, habitat::Habitat, inner_rect};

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
    assert!(mode.defer_zoom(0.75));
    mode.selected = None;
    assert_eq!(
        mode.refresh(&mut cfg, (-1920., -40.), monitors),
        Some(ordinary)
    );
    assert_eq!(cfg.display_scale, 0.75);
    assert_eq!(cfg.z_order, ZOrder::Front);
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
    let (back, scene) = Scenery::bake(&cfg, Some(fit), &LookConfig::default(), &cage, &loader);
    let mut whole = back.clone();
    scene.expand(&mut whole, &Cycle::default());
    assert!((185..=195).contains(&whole.rgba[3]));
    let mut night = Cycle::default();
    assert!(night.select(&cfg, (back.w as i32 - 50, 33)));
    assert!(night.update(&cfg, false, false));
    assert!(!night.lamps_on());
    night.finish(&mut whole);
    let mut actual = back;
    night.finish(&mut actual);
    scene.expand(&mut actual, &night);
    assert!(actual.rgba == whole.rgba);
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
