use super::*;
use crate::vivarium::pet_menu as labels;

pub(super) const WALLPAPER: usize = 300;
pub(super) const LAST_DISPLAY: usize = WALLPAPER + 64;
const ADD: [usize; 3] = [IDM_ADD_BD, IDM_ADD_PT, IDM_ADD_LG];
const MOVE_ONE: usize = 31;
const REMOVE_ONE: usize = 32;

fn item(menu: HMENU, flags: u32, id: usize, title: &str) {
    unsafe {
        AppendMenuW(menu, flags, id, to_wide(title).as_ptr());
    }
}

pub(super) fn sections(menu: HMENU, app: &mut AppState, glass: bool) {
    let ja = app.lang == "ja";
    let [pets_title, cage_title] = labels::sections(ja);
    let [show, library] = labels::vivarium_titles(ja);
    unsafe {
        let pets = CreatePopupMenu();
        let cages = CreatePopupMenu();
        item(menu, MF_POPUP, pets as usize, pets_title);
        item(menu, MF_POPUP, cages as usize, cage_title);
        for (species, id) in labels::SPECIES.into_iter().zip(ADD) {
            let enabled = !glass || app.cage.as_mut().and_then(|c| c.foot(species)).is_some();
            item(
                pets,
                if enabled { MF_STRING } else { MF_GRAYED },
                id,
                &labels::add_label(species, ja),
            );
        }
        AppendMenuW(pets, MF_SEPARATOR, 0, ptr::null());
        let [enter, leave] = labels::group_titles(ja);
        item(pets, MF_STRING, cage::ENTER, enter);
        item(pets, MF_STRING, cage::LEAVE, leave);
        let editing = app.cage.as_ref().is_some_and(cage::Cage::editing);
        let shown = app.cage.as_ref().is_some_and(cage::Cage::visible);
        item(
            cages,
            (if shown { MF_CHECKED } else { MF_STRING }) | if editing { MF_GRAYED } else { 0 },
            IDM_SHOW_CAGE,
            show,
        );
        item(cages, MF_STRING, IDM_LIBRARY, library);
        if let Some(c) = &mut app.cage {
            let sub = CreatePopupMenu();
            for (index, (label, selected)) in c.wallpaper_choices(ja).iter().enumerate() {
                item(sub, if *selected { MF_CHECKED } else { MF_STRING }, WALLPAPER + index, &label.replace('&', "&&"));
            }
            item(cages, MF_POPUP | if editing { MF_GRAYED } else { 0 }, sub as usize,
                crate::vivarium::wallpaper::title(ja));
        }
        item(
            cages,
            if shown { MF_STRING } else { MF_GRAYED },
            IDM_EDIT,
            if ja {
                "ケージを編集…"
            } else {
                "Edit Vivarium…"
            },
        );
    }
}

fn track(menu: HMENU, owner: HWND) -> usize {
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        SetForegroundWindow(owner);
        let choice = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            p.x,
            p.y,
            0,
            owner,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(owner, WM_NULL, 0, 0);
        choice as usize
    }
}

pub(super) fn glass(owner: HWND) {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            sections(menu, app, true);
        }
    });
    let choice = track(menu, owner);
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            command(app, choice, true);
        }
    });
}

pub(super) fn command(app: &mut AppState, choice: usize, glass: bool) {
    match choice {
        cage::ENTER => cage::enter(app, None),
        cage::LEAVE => cage::leave(app, None),
        WALLPAPER..=LAST_DISPLAY => {
            if let Some(c) = &mut app.cage {
                c.choose_wallpaper(choice - WALLPAPER, &mut app.chars);
            }
        }
        IDM_EDIT => {
            if let Some(c) = &mut app.cage {
                if let Err(e) = c.edit(&mut app.chars, &app.lang) {
                    eprintln!("Cannot open Vivarium editor: {e}");
                }
            }
        }
        IDM_SHOW_CAGE => {
            if let Some(c) = app.cage.as_mut().filter(|c| !c.editing()) {
                c.toggle(&mut app.chars);
            }
        }
        IDM_SYNC => {
            if let Err(e) = app.sync.open(&app.lang) {
                eprintln!("Cannot open Sync Status: {e}");
            }
        }
        IDM_LIBRARY => {
            if let Err(e) = app.library.open(&app.lang) {
                eprintln!("Cannot open cage library: {e}");
            }
        }
        _ => {
            let Some(i) = ADD.iter().position(|id| *id == choice) else {
                return;
            };
            let species = labels::SPECIES[i];
            let place = if glass {
                let Some(point) = app.cage.as_mut().and_then(|c| c.foot(species)) else {
                    return;
                };
                Some(point)
            } else {
                None
            };
            let spawn = next_pet(app, species);
            let (assets, config) = match species {
                "bearded_dragon" => (
                    windows_coated(species, &app.bd_assets, app.sprite_size, spawn.coat),
                    app.bd_config.clone(),
                ),
                "pond_turtle" => (
                    windows_coated(species, &app.pt_assets, app.sprite_size, spawn.coat),
                    app.pt_config.clone(),
                ),
                _ => (app.lg_assets.clone(), app.lg_config.clone()),
            };
            let mut ch = unsafe { spawn_char_hwnd(&windows_wm::screen_info(), assets, config, species) };
            ch.pet_name = spawn.name;
            ch.pet_profile = spawn.profile_id.map(|id| (species, id));
            if let Some(point) = place {
                cage::house_pet(&mut ch, point);
                if let Some(c) = app.cage.as_mut().filter(|c| !c.visible()) {
                    c.toggle(&mut app.chars);
                }
            }
            app.chars.push(ch);
        }
    }
}

pub(super) fn individual(owner: HWND, target: HWND, resident: bool) {
    let Some((id, ja, name, usable, removable)) = APP.with(|cell| {
        let mut state = cell.borrow_mut();
        let app = state.as_mut()?;
        let ch = app
            .chars
            .iter()
            .find(|ch| ch.hwnd == target && ch.occupant.is_some() == resident)?;
        let ja = app.lang == "ja";
        let name = labels::name(ch.pet_name.as_deref(), ch.species, ja).to_owned();
        let usable = resident || app.cage.as_mut().and_then(|c| c.foot(ch.species)).is_some();
        Some((ch.menu_id, ja, name, usable, app.chars.len() > 1))
    }) else {
        return;
    };
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    item(menu, MF_GRAYED, 0, &name.replace('&', "&&"));
    item(
        menu,
        if usable { MF_STRING } else { MF_GRAYED },
        MOVE_ONE,
        labels::move_label(resident, ja),
    );
    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    }
    item(
        menu,
        if removable { MF_STRING } else { MF_GRAYED },
        REMOVE_ONE,
        labels::remove_label(ja),
    );
    match track(menu, owner) {
        MOVE_ONE if usable => APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                if !app
                    .chars
                    .iter()
                    .any(|ch| ch.menu_id == id && ch.occupant.is_some() == resident)
                {
                    return;
                }
                if resident {
                    cage::leave(app, Some(id));
                } else {
                    cage::enter(app, Some(id));
                }
            }
        }),
        REMOVE_ONE if removable => {
            let survivor = || {
                APP.with(|cell| {
                    let state = cell.borrow();
                    let app = state.as_ref()?;
                    let i = labels::removal_index(&app.chars, id, |ch| ch.menu_id)?;
                    Some(app.chars[usize::from(i == 0)].hwnd)
                })
            };
            if survivor().is_none() {
                return;
            }
            let (title, detail) = labels::confirmation(&name, ja);
            unsafe {
                if MessageBoxW(
                    owner,
                    to_wide(detail).as_ptr(),
                    to_wide(&title).as_ptr(),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                ) == IDYES
                {
                    if let Some(h) = survivor() {
                        PostMessageW(h, WM_APP_REMOVE_CHAR, id, 0);
                    }
                }
            }
        }
        _ => {}
    }
}
