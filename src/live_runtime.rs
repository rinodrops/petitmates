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
