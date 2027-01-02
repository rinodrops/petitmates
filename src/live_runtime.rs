//! Shared by the two native event loops. A save never reconstructs AppState.
use super::*;

pub(super) fn speech_lock(last: Option<Instant>, now: Instant, interval: f64) -> f64 {
    last.map_or(0., |t| {
        (interval - now.saturating_duration_since(t).as_secs_f64()).max(0.)
    })
}

pub(super) struct Feedback {
    tx: std::sync::mpsc::Sender<bool>,
    geometry: bool,
    pets: bool,
}

pub(super) fn apply(app: &mut AppState) -> Option<Feedback> {
    let changes = crate::user_config::live::take()?;
    if let Some(size) = changes.size {
        app.sprite_size = f64::from(size);
        app.bd_assets = app.bd_assets.resized(app.sprite_size);
        app.pt_assets = app.pt_assets.resized(app.sprite_size);
        app.lg_assets = app.lg_assets.resized(app.sprite_size);
    }
    apply_profiles(app, &changes);
    if let Some((ac, battery)) = changes.rates {
        app.tick_rate_ac = ac;
        app.tick_rate_battery = battery;
        app.tick_rate = if crate::power::on_ac_power() {
            ac
        } else {
            battery
        };
    }
    if let Some(font) = changes.font_size {
        app.font_size = font as _;
    }
    if let Some(speech) = changes.speech {
        if !speech.enabled {
            for pet in &mut app.chars {
                pet.bubble_state = None;
                #[cfg(target_os = "macos")]
                if let Some(panel) = pet.bubble_panel.take() {
                    unsafe { panel.orderOut(None) };
                }
                #[cfg(windows)]
                if !pet.bubble_hwnd.is_null() {
                    unsafe { ShowWindow(pet.bubble_hwnd, SW_HIDE) };
                }
            }
        }
        app.speech_cfg = speech;
    }
    #[cfg(target_os = "macos")]
    let cage = app.vivarium.as_mut();
    #[cfg(windows)]
    let cage = app.cage.as_mut();
    if let Some(cage) = cage {
        cage.wallpaper.queue(changes.zoom, changes.level);
        if let Some(hide) = changes.hide_clock {
            cage.cfg.hide_clock = hide;
        }
        if let Some(opaque) = changes.opaque {
            cage.cfg.keep_opaque_on_hover = opaque;
        }
    }

    #[cfg(target_os = "macos")]
    let refresh = changes.weather.is_some() || changes.language.is_some();
    if let Some(lang) = changes.language {
        app.lang = crate::user_config::resolve_display_language(&lang);
    }
    if let Some(cfg) = changes.weather
        && cfg != app.weather_cfg
    {
        app.weather = crate::weather::spawn(&cfg);
        app.weather_cfg = cfg;
    }
    if let Some(cfg) = changes.sync {
        app.sync.reconfigure(&cfg, app.lang == "ja");
    }
    #[cfg(target_os = "macos")]
    if refresh {
        refresh_status_menu(
            &app._status_item,
            &app._menu_handler,
            MainThreadMarker::new().unwrap(),
            &app.lang,
            &app.weather_cfg,
        );
    }
    changes.feedback.map(|tx| Feedback {
        tx,
        geometry: changes.level.is_some() || changes.zoom.is_some(),
        pets: changes.size.is_some() || !changes.profiles.is_empty(),
    })
}

pub(super) fn report(app: &AppState, feedback: Option<Feedback>) {
    let Some(feedback) = feedback else {
        return;
    };
    #[cfg(target_os = "macos")]
    let cage = app.vivarium.as_ref();
    #[cfg(windows)]
    let cage = app.cage.as_ref();
    let waiting = feedback.pets
        && app
            .chars
            .iter()
            .any(|p| p.pending_traits.is_some() || p.assets.width() != app.sprite_size)
        || feedback.geometry && cage.is_some_and(|v| v.wallpaper.pending() || v.wallpaper.active());
    let _ = feedback.tx.send(waiting);
}

fn resident(pet: &CharState) -> Option<&crate::vivarium::habitat::Resident> {
    #[cfg(target_os = "macos")]
    {
        (pet.affiliation == Affiliation::Vivarium).then_some(&pet.resident)
    }
    #[cfg(windows)]
    {
        pet.occupant.as_ref().map(|o| &o.behavior)
    }
}

fn invalidate(pet: &mut CharState) {
    #[cfg(target_os = "macos")]
    {
        pet.display_pose = None;
        pet.last_rendered = None;
    }
    #[cfg(windows)]
    let _ = pet; // Each Free Roam upload uses the current sprite.
}

fn apply_profiles(app: &mut AppState, changes: &crate::user_config::live::Changes) {
    if changes.profiles.is_empty() {
        return;
    }
    let mut redraw = false;
    for pet in &mut app.chars {
        let Some(key) = pet.pet_profile.as_ref() else {
            continue;
        };
        let Some(update) = changes.profiles.get(key) else {
            continue;
        };
        let Some(profile) = update else {
            pet.startup_key = None;
            pet.pet_profile = None;
            pet.pending_traits = None;
            continue;
        };
        pet.pet_name.clone_from(&profile.name);
        pet.pending_traits = Some(profile.individual);
        if pet.assets.cage.coat() != profile.coat.filter(|c| !c.is_original()) {
            let base = match pet.species {
                "bearded_dragon" => &app.bd_assets,
                "pond_turtle" => &app.pt_assets,
                _ => &app.lg_assets,
            };
            pet.assets = base.styled(pet.assets.width(), profile.coat);
            redraw |= resident(pet).is_some();
            invalidate(pet);
        }
    }
    if redraw {
        #[cfg(target_os = "macos")]
        if let Some(v) = &mut app.vivarium {
            v.resident_dirty = true;
        }
        #[cfg(windows)]
        if let Some(c) = &mut app.cage {
            c.last_draw = None;
        }
    }
}

fn can_resize(surface: &Surface, state: &State) -> bool {
    matches!(surface, Surface::Desktop { .. } | Surface::WindowTop { .. })
        && matches!(
            state,
            State::Observing { .. }
                | State::Walking { .. }
                | State::Running { .. }
                | State::TurningAround { .. }
                | State::StandIdle { .. }
                | State::SitIdle { .. }
                | State::LieIdle { .. }
                | State::Sleeping { .. }
        )
}

pub(super) fn advance(app: &mut AppState) {
    for pet in &mut app.chars {
        if pet.assets.width() != app.sprite_size {
            #[cfg(windows)]
            let carried = app.cage.as_ref().is_some_and(|c| c.carrying(pet.hwnd));
            #[cfg(target_os = "macos")]
            let carried = app
                .vivarium
                .as_ref()
                .and_then(|v| v.transfer)
                .is_some_and(|t| t.id == pet.resident_id());
            if !carried && (resident(pet).is_some() || can_resize(&pet.surface, &pet.anim_state)) {
                let base = match pet.species {
                    "bearded_dragon" => &app.bd_assets,
                    "pond_turtle" => &app.pt_assets,
                    _ => &app.lg_assets,
                };
                pet.assets = base.styled(app.sprite_size, pet.assets.cage.coat());
                invalidate(pet);
            }
        }
        let Some(traits) = pet.pending_traits else {
            continue;
        };
        let safe = match resident(pet) {
            Some(r) => r.between_moves(),
            None => {
                matches!(
                    pet.surface,
                    Surface::Desktop { .. } | Surface::WindowTop { .. }
                ) && !matches!(
                    pet.anim_state,
                    State::Grabbed
                        | State::JumpRunup { .. }
                        | State::Walking { frame: 1.., .. }
                        | State::Running { frame: 1.., .. }
                )
            }
        };
        if safe {
            pet.pending_traits = None;
            if pet.behavior_engine.set_individual(pet.species, traits) {
                pet.effective_config = compute_effective_config(&pet.config, &pet.behavior_engine);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn support_is_required_before_switching_free_roam_size() {
        let resting = State::Observing {
            elapsed: 0.2,
            duration: 1.,
        };
        let window = Surface::WindowTop {
            win_id: 17,
            x_local: 31.,
        };
        assert!(can_resize(&window, &resting));
        assert!(!can_resize(&window, &State::Grabbed));
        assert!(!can_resize(&Surface::Airborne, &resting));
        assert!(!can_resize(
            &window,
            &State::ClimbingUp {
                frame: 0,
                frame_elapsed: 0.,
                wall_frames: 2
            }
        ));
    }

    #[test]
    fn editing_the_interval_never_restarts_or_forgives_the_shared_lock() {
        let now = Instant::now();
        let last = Some(now - std::time::Duration::from_secs(12));
        assert_eq!(speech_lock(None, now, 120.), 0.);
        assert_eq!(speech_lock(last, now, 30.), 18.);
        assert_eq!(speech_lock(last, now, 5.), 0.);
        assert_eq!(speech_lock(last, now, 60.), 48.);
    }
}
