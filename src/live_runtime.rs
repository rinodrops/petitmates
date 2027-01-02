//! Shared by the two native event loops. A save never reconstructs AppState.
use super::*;

pub(super) fn speech_lock(last: Option<Instant>, now: Instant, interval: f64) -> f64 {
    last.map_or(0., |t| {
        (interval - now.saturating_duration_since(t).as_secs_f64()).max(0.)
    })
}

pub(super) fn apply(app: &mut AppState) {
    let Some(changes) = crate::user_config::live::take() else {
        return;
    };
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
        if let Some(hide) = changes.hide_clock {
            cage.cfg.hide_clock = hide;
        }
        if let Some(opaque) = changes.opaque {
            cage.cfg.keep_opaque_on_hover = opaque;
        }
    }

    if let Some(lang) = changes.language {
        app.lang = crate::user_config::resolve_display_language(&lang);
        #[cfg(target_os = "macos")]
        refresh_status_menu(
            &app._status_item,
            &app._menu_handler,
            MainThreadMarker::new().unwrap(),
            &app.lang,
            &app.weather_cfg,
        );
    }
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
            pet.assets = base.styled(app.sprite_size, profile.coat);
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

pub(super) fn advance(app: &mut AppState) {
    for pet in &mut app.chars {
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
    fn editing_the_interval_never_restarts_or_forgives_the_shared_lock() {
        let now = Instant::now();
        let last = Some(now - std::time::Duration::from_secs(12));
        assert_eq!(speech_lock(None, now, 120.), 0.);
        assert_eq!(speech_lock(last, now, 30.), 18.);
        assert_eq!(speech_lock(last, now, 5.), 0.);
        assert_eq!(speech_lock(last, now, 60.), 48.);
    }
}
