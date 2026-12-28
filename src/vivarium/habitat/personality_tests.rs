//! Regression traces for the built-in layouts and species in v2.1.0.

use super::*;
use crate::vivarium::personality::{Effects, Traits};
use crate::vivarium::{LayoutLoader, inner_rect};
use rand::{SeedableRng, rngs::SmallRng};
use std::fmt::Write;

const CASES: [(&str, Habitat); 3] = [
    ("bearded_dragon", Habitat::Dry),
    ("pond_turtle", Habitat::Pond),
    ("leopard_gecko", Habitat::Shelters),
];

fn trace() -> String {
    let mut log = String::new();
    for (species, habitat) in CASES {
        let cage = LayoutLoader::preset(habitat).cage(inner_rect(logical_width(120), 464));
        let (mut x, mut y) = foothold(&cage, species, 525.).unwrap();
        let mut resident = Resident::default();
        let engine = crate::anim_trigger::BehaviorEngine::new(
            species,
            crate::anim_trigger::builtins(species),
            &Default::default(),
            Default::default(),
        );
        resident.effects = engine.vivarium_effects();
        assert_eq!(resident.effects, Default::default());
        let mut facing = Dir::Left;
        let mut rng = SmallRng::seed_from_u64(99);
        writeln!(log, "{species} (tick activity goal seconds first_dx)").unwrap();
        for tick in 0..2200 {
            let previous_x = x;
            let choosing = resident.target.is_none();
            resident.tick(
                species,
                &cage,
                &mut x,
                &mut y,
                &mut facing,
                0.1,
                tick < 1200,
                &mut rng,
            );
            if choosing && let Some(goal) = resident.target {
                writeln!(
                    log,
                    "{tick} {:?} {goal:.2} {:.4} {:.2}",
                    resident.activity,
                    resident.remaining,
                    x - previous_x
                )
                .unwrap();
            }
        }
    }
    log
}

#[test]
fn defaults_match_v2_1_0() {
    assert_eq!(trace(), include_str!("v2_1_0.txt").replace("\r\n", "\n"));
}

fn effects(species: &str, offsets: Traits) -> Effects {
    Traits::reference(species).effects(species, offsets)
}

#[test]
fn traits_change_only_eligible_periods_and_motion() {
    for (species, habitat) in CASES {
        let cage = LayoutLoader::preset(habitat).cage(inner_rect(logical_width(120), 464));
        let factor = |activity, offsets, breaths| {
            Resident {
                activity,
                effects: effects(species, offsets),
                breaths,
                ..Default::default()
            }
            .dwell_factor(species, &cage)
        };
        let active = Traits {
            activity: 0.2,
            ..Default::default()
        };
        let bold = Traits {
            boldness: 0.2,
            ..Default::default()
        };
        let fast = Traits {
            agility: 0.2,
            ..Default::default()
        };
        let (rest, open) = match species {
            "bearded_dragon" => (Activity::Cool, Activity::Bask),
            "pond_turtle" => (Activity::Rest, Activity::Bask),
            _ => (Activity::Hide, Activity::Cool),
        };
        assert!((factor(rest, active, 2) - 0.9).abs() < 1e-12);
        assert!((factor(open, bold, 2) - 1.1).abs() < 1e-12);
        assert_eq!(factor(rest, bold, 2), 1.);
        assert_eq!(factor(open, active, 2), 1.);
        assert_eq!(factor(rest, fast, 2), 1.);
        if species == "pond_turtle" {
            assert_eq!(factor(Activity::Rest, active, 1), 1.);
        }
        for action in [Activity::Breathe, Activity::Sleep, Activity::Stir] {
            assert_eq!(factor(action, active, 2), 1.);
            assert_eq!(factor(action, bold, 2), 1.);
        }

        let speed = |activity, offsets| {
            let (mut x, mut y) = (525., 0.);
            let mut facing = Dir::Right;
            let mut resident = Resident {
                effects: effects(species, offsets),
                activity,
                target: Some(625.),
                ..Default::default()
            };
            resident.tick(
                species,
                &cage,
                &mut x,
                &mut y,
                &mut facing,
                0.1,
                true,
                &mut SmallRng::seed_from_u64(4),
            );
            (x - 525.) / 0.1
        };
        let normal = speed(open, Traits::default());
        assert!((speed(open, fast) / normal - 1.08).abs() < 1e-10);
        assert_eq!(speed(Activity::Breathe, fast), normal);
    }
}

#[test]
fn curiosity_changes_choices_only_among_reachable_destinations() {
    let mut dry =
        (*LayoutLoader::preset(Habitat::Dry).cage(inner_rect(logical_width(120), 464))).clone();
    let mut extra = dry.lamps[0];
    extra.origin.0 = 290.;
    dry.lamps.push(extra);
    let shelters = LayoutLoader::preset(Habitat::Shelters).cage(dry.inner);
    let pond = LayoutLoader::preset(Habitat::Pond).cage(dry.inner);
    let bottom = pond.pool_rest_x.unwrap();
    let last = pond.turtle_landings[0];
    let choices = |curiosity| {
        let with_trait = |species, activity| Resident {
            activity,
            effects: effects(
                species,
                Traits {
                    curiosity,
                    ..Default::default()
                },
            ),
            ..Default::default()
        };
        let mut dragon = with_trait("bearded_dragon", Activity::Bask);
        let mut gecko = with_trait("leopard_gecko", Activity::Hide);
        let mut turtle = with_trait("pond_turtle", Activity::Bask);
        let usual = dragon.destination("bearded_dragon", &dry, 900., None);
        let mut rng = SmallRng::seed_from_u64(2);
        let (mut other_lamp, mut far_door, mut other_bank) = (0, 0, 0);
        for _ in 0..256 {
            dragon.last_lamp = Some(usual);
            if dragon.choose_lamp(&dry, 900., usual, &mut rng) != usual {
                other_lamp += 1;
            }
            gecko.visited_shelters.clear();
            if gecko.choose_shelter(&shelters, 200., &mut rng).unwrap() > 850. {
                far_door += 1;
            }
            turtle.last_landing = Some(last);
            if (turtle.choose_landing(&pond, bottom, &mut rng).unwrap() - last).abs() > 1. {
                other_bank += 1;
            }
        }
        (other_lamp, far_door, other_bank)
    };
    let low = choices(-0.2);
    let high = choices(0.2);
    assert!(
        low.0 < high.0 && low.1 < high.1 && low.2 < high.2,
        "{low:?} {high:?}"
    );
    dry.lamps[1].origin.0 = -500.;
    let mut dragon = Resident {
        activity: Activity::Bask,
        effects: effects(
            "bearded_dragon",
            Traits {
                curiosity: 0.2,
                ..Default::default()
            },
        ),
        ..Default::default()
    };
    let mut rng = SmallRng::seed_from_u64(10);
    let goal = dragon.destination("bearded_dragon", &dry, 900., None);
    for _ in 0..64 {
        assert_eq!(dragon.choose_lamp(&dry, 900., goal, &mut rng), goal);
    }
}

#[test]
fn all_trait_extremes_keep_species_routines() {
    for (species, habitat) in CASES {
        let cage = LayoutLoader::preset(habitat).cage(inner_rect(logical_width(120), 464));
        for mask in 0..16 {
            let sign = |bit: i32| if mask & (1 << bit) == 0 { -0.2 } else { 0.2 };
            let mut resident = Resident {
                effects: effects(
                    species,
                    Traits {
                        activity: sign(0),
                        curiosity: sign(1),
                        boldness: sign(2),
                        agility: sign(3),
                    },
                ),
                ..Default::default()
            };
            let mut rng = SmallRng::seed_from_u64(99);
            let (mut x, mut y) = foothold(&cage, species, 525.).unwrap();
            let mut facing = Dir::Left;
            let mut daytime = Vec::new();
            let mut night = Vec::new();
            let mut doors = std::collections::BTreeSet::new();
            for tick in 0..4200 {
                let day = tick < 2400;
                resident.tick(
                    species,
                    &cage,
                    &mut x,
                    &mut y,
                    &mut facing,
                    0.1,
                    day,
                    &mut rng,
                );
                if resident.walking || resident.target.is_none() {
                    continue;
                }
                let seen = if day { &mut daytime } else { &mut night };
                if seen.last() != Some(&resident.activity) {
                    seen.push(resident.activity);
                }
                if resident.activity == Activity::Hide {
                    doors.insert(*resident.visited_shelters.last().unwrap());
                }
                if resident.activity == Activity::Breathe {
                    assert!(nose_fits_in_pool(&cage, x));
                    assert!((cage.depth_at(x, y) - BREATH_DEPTH).abs() <= 7.);
                }
                if resident.activity == Activity::Bask {
                    assert!(cage.depth_at(x, y) <= 1.);
                }
            }
            if species == "leopard_gecko" {
                assert_eq!(doors.len(), 3);
                assert!(night.contains(&Activity::Cool) && !night.contains(&Activity::Sleep));
            } else {
                assert!(daytime.contains(&Activity::Bask) && night.contains(&Activity::Sleep));
                if species == "pond_turtle" {
                    assert!(daytime.contains(&Activity::Breathe));
                } else {
                    assert!(daytime.contains(&Activity::Cool));
                }
            }
        }
    }
}
