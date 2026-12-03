use super::*;
use crate::vivarium::pet_menu as labels;
use objc2::runtime::Sel;

const TRAY_ADD: isize = 30;
const GLASS_ADD: isize = 40;

fn entry(
    menu: &NSMenu,
    title: &str,
    action: Option<Sel>,
    tag: isize,
    enabled: bool,
    handler: &MenuDelegate,
) {
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(handler.mtm()),
            &NSString::from_str(title),
            action,
            &NSString::from_str(""),
        );
        item.setTarget(Some(handler));
        item.setTag(tag);
        item.setEnabled(enabled);
        menu.addItem(&item);
    }
}

pub(super) fn sections(
    menu: &NSMenu,
    handler: &MenuDelegate,
    ja: bool,
    glass: bool,
    usable: [bool; 3],
) {
    let mt = handler.mtm();
    let submenu = |title: &str| unsafe {
        let sub = NSMenu::new(mt);
        sub.setAutoenablesItems(false);
        let item = NSMenuItem::new(mt);
        item.setTitle(&NSString::from_str(title));
        item.setSubmenu(Some(&sub));
        menu.addItem(&item);
        sub
    };
    let pets = submenu(if ja { "ペット" } else { "Pets" });
    let cage = submenu(if ja { "ケージ" } else { "Cage" });
    unsafe {
        let _: () = msg_send![&*cage, setDelegate: handler];
    }
    for (i, species) in labels::SPECIES.iter().enumerate() {
        let tag = if glass { GLASS_ADD } else { TRAY_ADD } + i as isize;
        entry(
            &pets,
            &labels::add_label(species, ja),
            Some(objc2::sel!(addMenuPet:)),
            tag,
            usable[i],
            handler,
        );
    }
    pets.addItem(&NSMenuItem::separatorItem(mt));
    let [enter, leave] = vivarium::group_menu_titles(ja);
    entry(
        &pets,
        enter,
        Some(objc2::sel!(putInVivarium:)),
        0,
        true,
        handler,
    );
    entry(
        &pets,
        leave,
        Some(objc2::sel!(letOutVivarium:)),
        0,
        true,
        handler,
    );
    for (title, action, tag) in [
        (
            if ja {
                "ケージを表示"
            } else {
                "Show Cage"
            },
            objc2::sel!(toggleCage:),
            20,
        ),
        (
            if ja {
                "ケージ一覧…"
            } else {
                "Cage Library…"
            },
            objc2::sel!(openCageLibrary:),
            21,
        ),
        (
            if ja {
                "ケージを編集…"
            } else {
                "Edit Vivarium…"
            },
            objc2::sel!(editVivarium:),
            22,
        ),
    ] {
        entry(&cage, title, Some(action), tag, true, handler);
    }
}

fn foot(app: &mut AppState, species: &str) -> Option<(f64, f64)> {
    app.vivi_layout
        .menu_foot(&app.vivarium.as_ref()?.cfg, species)
}

pub(super) fn context(
    app: &mut AppState,
    window: isize,
) -> Option<(Retained<NSMenu>, Retained<NSImageView>)> {
    if app.editor.is_some() {
        return None;
    }
    let ja = app.lang == "ja";
    let menu = NSMenu::new(app._menu_handler.mtm());
    menu.setAutoenablesItems(false);
    let free = app.chars.iter().find(|ch| {
        ch.affiliation == Affiliation::Desktop
            && ch.light == DragLight::Hover
            && ch.panel.windowNumber() == window
    });
    let (ch, view) = if let Some(ch) = free {
        (ch, ch.image_view.clone())
    } else {
        let v = app
            .vivarium
            .as_ref()
            .filter(|v| v.cfg.enabled && v.panel.windowNumber() == window)?;
        let view = v.image_view.clone();
        if let Some(id) = v.residents.hover {
            (
                app.chars
                    .iter()
                    .find(|ch| ch.affiliation == Affiliation::Vivarium && ch.resident_id() == id)?,
                view,
            )
        } else {
            if v.light != DragLight::Hover {
                return None;
            }
            let usable = labels::SPECIES.map(|s| foot(app, s).is_some());
            sections(&menu, &app._menu_handler, ja, true, usable);
            return Some((menu, view));
        }
    };
    let resident = ch.affiliation == Affiliation::Vivarium;
    let id = ch.menu_id as isize;
    let species = ch.species;
    entry(
        &menu,
        labels::name(ch.pet_name.as_deref(), species, ja),
        None,
        0,
        false,
        &app._menu_handler,
    );
    let usable = resident || foot(app, species).is_some();
    let action = if resident {
        objc2::sel!(releaseMenuPet:)
    } else {
        objc2::sel!(enterMenuPet:)
    };
    entry(
        &menu,
        labels::move_label(resident, ja),
        Some(action),
        id,
        usable,
        &app._menu_handler,
    );
    menu.addItem(&NSMenuItem::separatorItem(app._menu_handler.mtm()));
    entry(
        &menu,
        labels::remove_label(ja),
        Some(objc2::sel!(removeMenuPet:)),
        id,
        app.chars.len() > 1,
        &app._menu_handler,
    );
    Some((menu, view))
}

pub(super) fn add(app: &mut AppState, tag: isize, mt: MainThreadMarker) {
    let glass = tag >= GLASS_ADD;
    let Some(&species) =
        labels::SPECIES.get((tag - if glass { GLASS_ADD } else { TRAY_ADD }) as usize)
    else {
        return;
    };
    let place = if glass {
        let Some(point) = foot(app, species) else {
            return;
        };
        Some(point)
    } else {
        None
    };
    let Some(si) = macos_wm::screen_info(mt) else {
        return;
    };
    let spawn = next_pet(app, species);
    let (assets, cfg) = match species {
        "bearded_dragon" => (
            assets_for_species(species, &app.bd_assets, app.sprite_size, spawn.coat),
            app.bd_config.clone(),
        ),
        "pond_turtle" => (
            assets_for_species(species, &app.pt_assets, app.sprite_size, spawn.coat),
            app.pt_config.clone(),
        ),
        _ => (app.lg_assets.clone(), app.lg_config.clone()),
    };
    let mut ch = spawn_char(assets, cfg, &si, mt, false, species);
    ch.pet_name = spawn.name;
    ch.pet_profile = spawn.profile_id.map(|id| (species, id));
    if let Some(point) = place {
        house_pet(&mut ch, point);
        show_cage(app);
    }
    app.chars.push(ch);
}

pub(super) fn show_cage(app: &mut AppState) {
    if let Some(v) = &mut app.vivarium {
        if !v.cfg.enabled {
            v.cfg.enabled = true;
            unsafe {
                v.panel.orderFront(None);
            }
        }
        v.dirty = true;
    }
}

pub(super) fn move_one(app: &mut AppState, id: usize, release: bool, mt: MainThreadMarker) {
    let Some(i) = app
        .chars
        .iter()
        .position(|ch| ch.menu_id == id && (ch.affiliation == Affiliation::Vivarium) == release)
    else {
        return;
    };
    cancel_transfer(app);
    if release {
        let (Some(v), Some(si)) = (&mut app.vivarium, macos_wm::screen_info(mt)) else {
            return;
        };
        release_at(&mut app.chars[i], v, &si);
        v.dirty = true;
    } else if let Some(point) = foot(app, app.chars[i].species) {
        house_pet(&mut app.chars[i], point);
        show_cage(app);
    }
}

pub(super) fn release_at(ch: &mut CharState, v: &VivariumWindow, si: &ScreenInfo) {
    let frame = unsafe { v.panel.frame() };
    let size = unsafe { ch.panel.frame().size };
    let origin = NSPoint::new(
        frame.origin.x + ch.vivi_x * frame.size.width / v.cfg.logical_w as f64 - size.width / 2.,
        frame.origin.y + frame.size.height * (1. - ch.vivi_y / v.cfg.logical_h as f64),
    );
    ch.char_pos = (origin.x, si.height - origin.y - size.height);
    ch.last_tick = Instant::now();
    unsafe {
        ch.panel.setFrameOrigin(origin);
    }
    return_to_desktop(ch);
}

pub(super) fn remove(id: usize, mt: MainThreadMarker) {
    let Some((title, detail, ja)) = APP.with(|cell| {
        let b = cell.borrow();
        let app = b.as_ref().filter(|a| a.chars.len() > 1)?;
        let ch = app.chars.iter().find(|ch| ch.menu_id == id)?;
        let ja = app.lang == "ja";
        let (title, detail) =
            labels::confirmation(labels::name(ch.pet_name.as_deref(), ch.species, ja), ja);
        Some((title, detail, ja))
    }) else {
        return;
    };
    unsafe {
        let alert = NSAlert::init(NSAlert::alloc(mt));
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(&NSString::from_str(detail));
        alert.addButtonWithTitle(&NSString::from_str(if ja {
            "キャンセル"
        } else {
            "Cancel"
        }));
        alert.addButtonWithTitle(&NSString::from_str(if ja { "削除" } else { "Remove" }));
        if alert.runModal() != 1001 {
            return;
        }
    }
    APP.with(|cell| {
        let mut state = cell.borrow_mut();
        let Some(app) = state.as_mut().filter(|a| a.chars.len() > 1) else {
            return;
        };
        if let Some(i) = app.chars.iter().position(|ch| ch.menu_id == id) {
            cancel_transfer(app);
            let ch = app.chars.remove(i);
            unsafe {
                ch.panel.orderOut(None);
                if let Some(b) = ch.bubble_panel {
                    b.orderOut(None);
                }
            }
            if let Some(v) = &mut app.vivarium {
                v.dirty = true;
            }
        }
    });
}
