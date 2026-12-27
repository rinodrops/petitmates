//! AppKit owns the glass. The separate inspector sends commands to its live draft.
use super::*;
pub(super) use crate::vivarium::editor::Editor;
use crate::vivarium::editor::{HEIGHT, Outcome, WIDTH};

pub fn open(app: &mut AppState, mt: MainThreadMarker) {
    end_vivi_interact(app, true);
    cancel_transfer(app);
    if let Some(ed) = &mut app.editor {
        if let Err(err) = ed.focus() {
            eprintln!("Cannot focus inspector: {err}");
        }
        return;
    }
    let Some(v) = app.vivarium.as_mut() else {
        return;
    };
    v.suspend_wallpaper();
    let frame = v.panel.frame();
    let Some(screen) = v.panel.screen().or_else(|| NSScreen::mainScreen(mt)) else {
        return;
    };
    let vis = screen.visibleFrame();
    let right = frame.origin.x + frame.size.width + 12.;
    let x = if right + WIDTH <= vis.origin.x + vis.size.width {
        right
    } else {
        frame.origin.x - WIDTH - 12.
    };
    let clamp = |n: f64, lo: f64, hi: f64| n.clamp(lo, lo.max(hi));
    let height = HEIGHT + 36.;
    let bottom = clamp(
        frame.origin.y + (frame.size.height - height) / 2.,
        vis.origin.y,
        vis.origin.y + vis.size.height - height,
    );
    let top = macos_wm::screen_info_raw_full().height - bottom - height;
    let x = clamp(x, vis.origin.x, vis.origin.x + vis.size.width - WIDTH);
    match Editor::open(
        &app.lang,
        x.round() as i32,
        top.round() as i32,
        &mut app.vivi_layout,
        &v.cfg,
    ) {
        Ok(editor) => app.editor = Some(editor),
        Err(e) => {
            eprintln!("Cannot open inspector: {e}");
            return;
        }
    }
    v.residents.cancel();
    v.resident_dirty = true;
    // Keep the editing glass above normal windows and below the floating inspector.
    v.panel.setLevel(2);
    v.panel.orderFrontRegardless();
    v.panel.setIgnoresMouseEvents(false);
    v.dirty = true;
}
pub fn close(app: &mut AppState) {
    app.editor = None;
    if let Some(v) = &mut app.vivarium {
        v.layer_back = None;
        v.dirty = true;
        apply_vivarium_z(&v.panel, v.cfg.z_order);
    }
    update_cmd_hit_participation(app);
}

pub fn poll(app: &mut AppState) {
    let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) else {
        return;
    };
    let residents = app
        .chars
        .iter()
        .enumerate()
        .filter(|(_, c)| c.affiliation == Affiliation::Vivarium)
        .map(|(i, c)| (i, c.species, c.vivi_x));
    match ed.poll(&mut app.vivi_layout, v.cfg.habitat, residents) {
        Outcome::Continue => {
            if std::mem::take(&mut ed.dirty) {
                v.dirty = true;
                v.layer_back = None;
            }
        }
        Outcome::Close => close(app),
        Outcome::Applied(feet, modified) => {
            for (index, (x, y)) in feet {
                let ch = &mut app.chars[index];
                ch.vivi_x = x;
                ch.vivi_y = y;
                ch.resident = Resident::default();
            }
            close(app);
            if modified {
                app.library.reply(Ok(()));
            }
        }
    }
}

fn cage_point(v: &VivariumWindow, mouse: NSPoint) -> (f64, f64) {
    let f = v.panel.frame();
    (
        (mouse.x - f.origin.x) * v.cfg.logical_w as f64 / f.size.width,
        (f.origin.y + f.size.height - mouse.y) * v.cfg.logical_h as f64 / f.size.height,
    )
}
pub fn down(app: &mut AppState, mouse: NSPoint) -> bool {
    let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) else {
        return false;
    };
    if !point_in_ns_rect(v.panel.frame(), mouse) {
        return false;
    }
    let parts = &app.vivi_layout.parts;
    ed.session.down(cage_point(v, mouse), parts);
    ed.update(parts, None);
    v.dirty = true;
    true
}
pub fn dragged(app: &mut AppState, mouse: NSPoint) -> bool {
    let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) else {
        return false;
    };
    if !ed
        .session
        .dragged(cage_point(v, mouse), &app.vivi_layout.parts)
    {
        return false;
    }
    v.dirty = true;
    true
}
pub fn up(app: &mut AppState) -> bool {
    let Some(ed) = app.editor.as_mut() else {
        return false;
    };
    if !ed.session.up() {
        return false;
    }
    ed.update(&app.vivi_layout.parts, None);
    true
}
pub fn delete_focused(app: &mut AppState) -> bool {
    let Some(ed) = app.editor.as_mut() else {
        return false;
    };
    if !ed.session.delete_focused() {
        return false;
    }
    ed.update(&app.vivi_layout.parts, None);
    if let Some(v) = &mut app.vivarium {
        v.dirty = true;
    }
    true
}
