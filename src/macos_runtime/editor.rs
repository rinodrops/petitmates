//! In-place cage editing. The native utility panel and the cage share one draft.
use super::*;
use crate::vivarium::backdrops::ALL as BACKDROPS;
use crate::vivarium::edit::PX_PER_CM;
use crate::vivarium::editor::*;
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSPopUpButton, NSSegmentedControl, NSSlider, NSSwitch, NSTextField, NSView,
};
use std::collections::HashMap;

const PANEL_W: f64 = 480.;
const PANEL_H: f64 = 565.;
const MARGIN: f64 = 16.;
const CONTENT_W: f64 = PANEL_W - 2. * MARGIN;
const GAP: f64 = 8.;
const PROP_W: f64 = (CONTENT_W - 2. * GAP) / 3.;
const PROP_H: f64 = 123.;
const PROP_ART_H: u32 = 84;
const BG_W: f64 = (CONTENT_W - GAP) / 2.;
const BG_ART_W: u32 = 204;
const BG_ART_H: u32 = BG_ART_W * 2 / 3;
pub(super) struct Editor {
    panel: Retained<NSPanel>,
    view: Retained<NSView>,
    mt: MainThreadMarker,
    pub session: Session,
    names: HashMap<String, String>,
    icons: HashMap<String, Retained<NSImage>>,
    readouts: Vec<(isize, Retained<NSTextField>)>,
    status: Option<Retained<NSTextField>>,
}
fn green() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.37, 0.27, 1.)
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}
fn label(view: &NSView, mt: MainThreadMarker, s: &str, r: NSRect) -> Retained<NSTextField> {
    let f = NSTextField::labelWithString(&ns(s), mt);
    f.setFrame(r);
    view.addSubview(&f);
    f
}
fn button(
    view: &NSView,
    mt: MainThreadMarker,
    target: &MenuDelegate,
    tag: isize,
    s: &str,
    r: NSRect,
) -> Retained<NSButton> {
    let b = unsafe {
        NSButton::buttonWithTitle_target_action(&ns(s), Some(target), Some(objc2::sel!(cageEditAction:)), mt)
    };
    b.setTag(tag);
    b.setFrame(r);
    view.addSubview(&b);
    b
}
// AppKit's image-above-title layout scales previews down to make room for the bezel.
// Lay out the artwork and caption explicitly, leaving the full button clickable.
define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct PickerArtwork;

    impl PickerArtwork {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

fn style_picker(
    b: &NSButton,
    mt: MainThreadMarker,
    image: Option<&Retained<NSImage>>,
    art_height: f64,
    selected: bool,
) {
    let title = b.title();
    b.setTitle(&ns(""));
    b.setBezelStyle(NSBezelStyle::FlexiblePush);
    if selected {
        b.setBezelColor(Some(&green()));
    }
    let bounds = b.bounds();
    let art: Retained<PickerArtwork> = unsafe { msg_send![PickerArtwork::alloc(mt), initWithFrame: bounds] };
    unsafe {
        let _: () = msg_send![b, setAccessibilityLabel: &*title];
        let _: () = msg_send![b, setAccessibilitySelected: selected];
        let _: () = msg_send![&*art, setAccessibilityElement: false];
    }
    let width = bounds.size.width;
    let caption_top = bounds.size.height - 4. - art_height;
    if let Some(image) = image {
        let preview = NSImageView::initWithFrame(
            NSImageView::alloc(mt),
            rect(8., caption_top, width - 16., art_height),
        );
        preview.setImage(Some(image));
        art.addSubview(&preview);
    }
    let caption = label(
        &art,
        mt,
        &title.to_string(),
        rect(8., 2., width - 16., caption_top - 4.),
    );
    caption.setFont(Some(&NSFont::systemFontOfSize(12.)));
    if selected {
        caption.setTextColor(Some(&NSColor::whiteColor()));
    }
    b.addSubview(&art);
}

impl Editor {
    fn row(
        &mut self,
        t: &MenuDelegate,
        tag: isize,
        title: &str,
        y: f64,
        value: f64,
        min: f64,
        max: f64,
        unit: &str,
    ) {
        // Keep the full-size picker visible when a lamp adds a third slider.
        let paired = self.session.selected_beam().is_some() && matches!(tag, SCALE | ANGLE);
        let width = if paired { (CONTENT_W - 20.) / 2. } else { CONTENT_W };
        let left = if paired && tag == ANGLE {
            MARGIN + width + 20.
        } else {
            MARGIN
        };
        let title_width = if paired || tag == BEAM { 112. } else { 186. };
        label(
            &self.view,
            self.mt,
            title,
            rect(left + 2., y + 22., title_width, 18.),
        );
        let output = label(
            &self.view,
            self.mt,
            &format_value(value, unit),
            rect(left + width - 74., y + 22., 72., 18.),
        );
        self.readouts.push((tag, output));
        let slider = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                value,
                min,
                max,
                Some(t),
                Some(objc2::sel!(cageEditAction:)),
                self.mt,
            )
        };
        slider.setTrackFillColor(Some(&green()));
        slider.setTag(tag);
        slider.setFrame(rect(left, y, width, 21.));
        slider.setContinuous(true);
        unsafe {
            let _: () = msg_send![&*slider,setAccessibilityLabel:&*ns(title)];
        }
        self.view.addSubview(&slider);
    }
    fn rebuild(&mut self, target: &MenuDelegate, inner: vivarium::InnerRect, parts: &vivarium::PartCatalog) {
        let ja = self.session.ja;
        let mt = self.mt;
        for v in self.view.subviews().iter() {
            v.removeFromSuperview();
        }
        self.readouts.clear();
        let seg = NSSegmentedControl::initWithFrame(
            NSSegmentedControl::alloc(mt),
            rect(MARGIN, PANEL_H - 46., CONTENT_W, 30.),
        );
        seg.setSegmentCount(3);
        seg.setSelectedSegmentBezelColor(Some(&green()));
        for (i, s) in [
            jp(ja, "素材", "Props"),
            jp(ja, "水・地面", "Water & ground"),
            jp(ja, "背景", "Background"),
        ]
        .iter()
        .enumerate()
        {
            seg.setLabel_forSegment(&ns(s), i as isize);
            seg.setWidth_forSegment((CONTENT_W - 16.) / 3., i as isize);
        }
        seg.setSelectedSegment(self.session.tab);
        seg.setTag(1);
        unsafe {
            seg.setTarget(Some(target));
            seg.setAction(Some(objc2::sel!(cageEditAction:)));
        }
        self.view.addSubview(&seg);
        match self.session.tab {
            0 => {
                label(
                    &self.view,
                    mt,
                    jp(ja, "素材を選ぶ", "Choose a prop"),
                    rect(MARGIN, 485., 122., 20.),
                );
                let popup = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mt),
                    rect(143., 480., 181., 27.),
                    false,
                );
                popup.addItemWithTitle(&ns(jp(ja, "すべて", "All")));
                for category in GROUPS {
                    popup.addItemWithTitle(&ns(if ja { category.ja } else { category.en }));
                }
                popup.selectItemAtIndex(self.session.category as isize);
                popup.setTag(CATEGORY);
                unsafe {
                    popup.setTarget(Some(target));
                    popup.setAction(Some(objc2::sel!(cageEditAction:)));
                }
                self.view.addSubview(&popup);
                let ids: Vec<_> = picker_ids(self.session.category, parts).collect();
                let pages = ids.len().div_ceil(LIB_PAGE).max(1);
                self.session.page = self.session.page.min(pages - 1);
                if pages > 1 {
                    button(&self.view, mt, target, PREV, "‹", rect(344., 481., 35., 25.))
                        .setEnabled(self.session.page > 0);
                    label(
                        &self.view,
                        mt,
                        &format!("{}/{}", self.session.page + 1, pages),
                        rect(388., 484., 37., 18.),
                    );
                    button(&self.view, mt, target, NEXT, "›", rect(429., 481., 35., 25.))
                        .setEnabled(self.session.page + 1 < pages);
                }
                for (i, id) in ids
                    .iter()
                    .skip(self.session.page * LIB_PAGE)
                    .take(LIB_PAGE)
                    .enumerate()
                {
                    let name = &self.names[*id];
                    let p = &parts[*id];
                    let b = button(
                        &self.view,
                        mt,
                        target,
                        MATERIAL + i as isize,
                        &format!("{}\n{:.1} cm", name, p.dest_w as f64 / PX_PER_CM),
                        rect(
                            MARGIN + (i % 3) as f64 * (PROP_W + GAP),
                            350. - (i / 3) as f64 * (PROP_H + GAP),
                            PROP_W,
                            PROP_H,
                        ),
                    );
                    style_picker(
                        &b,
                        mt,
                        self.icons.get(*id),
                        PROP_ART_H as f64,
                        self.session.armed.as_deref() == Some(*id),
                    );
                }
                if let Some(i) = self.session.selected {
                    let inst = &self.session.draft.instances[i];
                    let scale = inst.scale;
                    let angle = inst.angle_deg;
                    let flipped = inst.flip_x;
                    let beam = self.session.selected_beam();
                    let size = label(
                        &self.view,
                        mt,
                        &self.session.dimensions(parts),
                        rect(MARGIN, 195., CONTENT_W, 21.),
                    );
                    self.readouts.push((-1, size));
                    self.row(
                        target,
                        SCALE,
                        jp(ja, "倍率", "Scale"),
                        149.,
                        scale * 100.,
                        50.,
                        150.,
                        "%",
                    );
                    self.row(
                        target,
                        ANGLE,
                        jp(ja, "角度", "Angle"),
                        if beam.is_some() { 149. } else { 103. },
                        angle,
                        -180.,
                        180.,
                        "°",
                    );
                    if let Some(degrees) = beam {
                        self.row(
                            target,
                            BEAM,
                            jp(ja, "光の広がり", "Beam spread"),
                            103.,
                            degrees as f64,
                            BEAM_MIN as f64,
                            BEAM_MAX as f64,
                            "°",
                        );
                        for (i, (tag, name)) in [
                            (BEAM_FOCUS, jp(ja, "集光", "Spot")),
                            (BEAM_NORMAL, jp(ja, "標準", "Standard")),
                            (BEAM_DIFFUSE, jp(ja, "拡散", "Flood")),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            button(
                                &self.view,
                                mt,
                                target,
                                tag,
                                name,
                                rect(133. + i as f64 * 82., 122., 78., 24.),
                            );
                        }
                    }
                    let title = jp(ja, "左右反転", "Flip horizontally");
                    label(&self.view, mt, title, rect(18., 78., 99., 20.));
                    let switch_x = if ja { 118. } else { 130. };
                    let flip = NSSwitch::initWithFrame(NSSwitch::alloc(mt), rect(switch_x, 76., 40., 24.));
                    flip.setTag(FLIP);
                    flip.setState(isize::from(flipped));
                    unsafe {
                        flip.setTarget(Some(target));
                        flip.setAction(Some(objc2::sel!(cageEditAction:)));
                        let _: () = msg_send![&*flip, setAccessibilityLabel: &*ns(title)];
                    }
                    self.view.addSubview(&flip);
                    button(
                        &self.view,
                        mt,
                        target,
                        REMOVE,
                        jp(ja, "選択した素材を削除", "Remove selected prop"),
                        rect(switch_x + 50., 74., 153., 29.),
                    );
                }
            }
            1 => {
                if let Some(b) = &self.session.draft.bank {
                    let right = b.pool_on_right;
                    let vals = self.session.terrain_values(parts).unwrap();
                    for (n, (title, lo, hi)) in [
                        (jp(ja, "水位", "Water level"), 3., 16.),
                        (jp(ja, "砂の厚さ", "Sand thickness"), 1., 5.),
                        (
                            jp(ja, "水場側の端から岸まで", "Bank start from pool end"),
                            0.,
                            inner.w as f64 / PX_PER_CM * 0.80,
                        ),
                        (jp(ja, "岸の高低差", "Bank rise"), 4., 15.),
                    ]
                    .iter()
                    .enumerate()
                    {
                        self.row(
                            target,
                            TERRAIN + n as isize,
                            title,
                            PANEL_H - 111. - n as f64 * 72.,
                            vals[n],
                            *lo,
                            *hi,
                            "cm",
                        );
                    }
                    label(
                        &self.view,
                        mt,
                        jp(
                            ja,
                            "水位はガラス底からの高さです。",
                            "Water level is measured from the glass bottom.",
                        ),
                        rect(MARGIN, 195., CONTENT_W, 22.),
                    );
                    label(
                        &self.view,
                        mt,
                        jp(ja, "水場の位置", "Pool side"),
                        rect(MARGIN, 150., 145., 22.),
                    );
                    let side = NSSegmentedControl::initWithFrame(
                        NSSegmentedControl::alloc(mt),
                        rect(155., 145., 180., 30.),
                    );
                    side.setSegmentCount(2);
                    side.setLabel_forSegment(&ns(jp(ja, "左", "Left")), 0);
                    side.setLabel_forSegment(&ns(jp(ja, "右", "Right")), 1);
                    side.setWidth_forSegment(78., 0);
                    side.setWidth_forSegment(78., 1);
                    side.setSelectedSegment(isize::from(right));
                    side.setSelectedSegmentBezelColor(Some(&green()));
                    side.setTag(POOL_SIDE);
                    unsafe {
                        side.setTarget(Some(target));
                        side.setAction(Some(objc2::sel!(cageEditAction:)));
                        let _: () =
                            msg_send![&*side, setAccessibilityLabel: &*ns(jp(ja, "水場の位置", "Pool side"))];
                    }
                    self.view.addSubview(&side);
                } else {
                    label(
                        &self.view,
                        mt,
                        jp(
                            ja,
                            "水域と岸は「浅瀬・陸場」で編集できます。",
                            "Water and terrain are available in the pond habitat.",
                        ),
                        rect(MARGIN, PANEL_H - 120., CONTENT_W, 50.),
                    );
                }
            }
            _ => {
                label(
                    &self.view,
                    mt,
                    jp(ja, "背景を選ぶ", "Choose a background"),
                    rect(MARGIN, 485., CONTENT_W, 20.),
                );
                let pages = BACKDROPS.len().div_ceil(BG_PAGE_SIZE);
                button(&self.view, mt, target, BG_PREV, "‹", rect(344., 481., 35., 25.))
                    .setEnabled(self.session.bg_page > 0);
                label(
                    &self.view,
                    mt,
                    &format!("{}/{}", self.session.bg_page + 1, pages),
                    rect(388., 484., 37., 18.),
                );
                button(&self.view, mt, target, BG_NEXT, "›", rect(429., 481., 35., 25.))
                    .setEnabled(self.session.bg_page + 1 < pages);
                for (slot, backdrop) in BACKDROPS
                    .iter()
                    .skip(self.session.bg_page * BG_PAGE_SIZE)
                    .take(BG_PAGE_SIZE)
                    .enumerate()
                {
                    let i = self.session.bg_page * BG_PAGE_SIZE + slot;
                    let name = if ja { backdrop.ja } else { backdrop.en };
                    let b = button(
                        &self.view,
                        mt,
                        target,
                        BG + i as isize,
                        name,
                        rect(
                            MARGIN + (slot % 2) as f64 * (BG_W + GAP),
                            304. - (slot / 2) as f64 * 176.,
                            BG_W,
                            168.,
                        ),
                    );
                    let active = self.session.active_bg() == backdrop.id;
                    style_picker(&b, mt, self.icons.get(backdrop.id), BG_ART_H as f64, active);
                }
            }
        }
        let hint = if self.session.armed.is_some() {
            jp(
                ja,
                "ケージ内の置きたい位置をクリック",
                "Click in the vivarium to place the prop",
            )
        } else if self.session.tab == 0 {
            jp(
                ja,
                "配置済みの素材はドラッグで移動できます。",
                "Drag a placed prop to move it.",
            )
        } else {
            ""
        };
        self.status = Some(label(&self.view, mt, hint, rect(MARGIN, 39., CONTENT_W, 33.)));
        button(
            &self.view,
            mt,
            target,
            CANCEL,
            jp(ja, "キャンセル", "Cancel"),
            rect(PANEL_W - 200., 7., 99., 30.),
        );
        let apply = button(
            &self.view,
            mt,
            target,
            APPLY,
            jp(ja, "確定", "Apply"),
            rect(PANEL_W - MARGIN - 84., 7., 84., 30.),
        );
        apply.setBezelColor(Some(&green()));
    }
    fn message(&self, s: &str) {
        if let Some(v) = &self.status {
            v.setStringValue(&ns(s));
        }
    }
}
fn format_value(v: f64, unit: &str) -> String {
    if unit == "cm" {
        format!("{v:.1} cm")
    } else {
        format!("{v:.0}{unit}")
    }
}
pub fn open(app: &mut AppState, mt: MainThreadMarker) {
    super::end_vivi_interact(app, true);
    cancel_transfer(app);
    if let Some(ed) = &app.editor {
        ed.panel.makeKeyAndOrderFront(None);
        return;
    }
    let Some(v) = app.vivarium.as_mut() else {
        return;
    };
    v.residents.cancel();
    v.resident_dirty = true;
    let ja = app.lang == "ja";
    let panel = unsafe {
        NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mt),
            rect(0., 0., PANEL_W, PANEL_H),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::UtilityWindow,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    panel.setTitle(&ns(jp(ja, "ケージを編集", "Edit Vivarium")));
    unsafe {
        panel.setReleasedWhenClosed(false);
    }
    panel.setHidesOnDeactivate(false);
    panel.setLevel(6);
    let frame = v.panel.frame();
    if let Some(screen) = v.panel.screen() {
        let vis = screen.visibleFrame();
        let right = frame.origin.x + frame.size.width + 12.;
        let x = if right + PANEL_W <= vis.origin.x + vis.size.width {
            right
        } else {
            frame.origin.x - PANEL_W - 12.
        };
        let h = panel.frame().size.height;
        let clamp = |n: f64, lo: f64, hi: f64| n.clamp(lo, lo.max(hi));
        panel.setFrameOrigin(NSPoint::new(
            clamp(x, vis.origin.x, vis.origin.x + vis.size.width - PANEL_W),
            clamp(
                frame.origin.y + (frame.size.height - h) / 2.,
                vis.origin.y,
                vis.origin.y + vis.size.height - h,
            ),
        ));
    }
    let view = NSView::initWithFrame(NSView::alloc(mt), rect(0., 0., PANEL_W, PANEL_H));
    panel.setContentView(Some(&view));
    let inner = vivarium::inner_rect(v.cfg.logical_w, v.cfg.logical_h);

    let session = Session::new(&mut app.vivi_layout, &v.cfg, ja);
    let parts = &app.vivi_layout.parts;
    let mut icons = HashMap::new();
    let mut names = HashMap::new();
    for id in picker_ids(0, parts) {
        names.insert(id.into(), prop_name(id, &parts[id], ja));
        if let Some(image) = art(parts, id) {
            let (width, height) = image.dimensions();
            icons.insert(
                id.into(),
                rgba_to_nsimage(&image, width, height, width as f64 / 2., height as f64 / 2.),
            );
        }
    }
    let bg_w = BG_ART_W * 2;
    let bg_h = BG_ART_H * 2;
    let checker = image::RgbaImage::from_fn(bg_w, bg_h, |x, y| {
        let gray = if (x / 16 + y / 16) % 2 == 0 { 221 } else { 240 };
        image::Rgba([gray, gray, gray, 255])
    });
    let bg_icon = |img: &image::RgbaImage| rgba_to_nsimage(img, bg_w, bg_h, BG_ART_W as f64, BG_ART_H as f64);
    icons.insert("".into(), bg_icon(&checker));
    for backdrop in BACKDROPS {
        let Some(bytes) = backdrop.jpeg else { continue };
        let id = backdrop.id;
        if let Ok(img) = image::load_from_memory(bytes) {
            let img = img
                .resize_to_fill(bg_w, bg_h, image::imageops::FilterType::Triangle)
                .to_rgba8();
            icons.insert(id.into(), bg_icon(&img));
        }
    }

    let mut ed = Editor {
        panel,
        view,
        mt,
        session,
        names,
        icons,
        readouts: Vec::new(),
        status: None,
    };
    ed.rebuild(&app._menu_handler, inner, parts);
    v.panel.setLevel(5);
    v.panel.orderFrontRegardless();
    v.panel.setIgnoresMouseEvents(false);
    NSApplication::sharedApplication(mt).activateIgnoringOtherApps(true);
    ed.panel.makeKeyAndOrderFront(None);
    app.editor = Some(ed);
    v.dirty = true;
}
pub fn close(app: &mut AppState) {
    if let Some(ed) = app.editor.take() {
        ed.panel.orderOut(None);
    }
    if let Some(v) = &mut app.vivarium {
        v.layer_back = None;
        v.dirty = true;
        apply_vivarium_z(&v.panel, v.cfg.z_order);
    }
    update_cmd_hit_participation(app);
}
pub fn closed(app: &AppState) -> bool {
    app.editor.as_ref().is_some_and(|ed| !ed.panel.isVisible())
}
pub fn action(app: &mut AppState, sender: &AnyObject) {
    let tag: isize = unsafe { msg_send![sender, tag] };
    let Some(ed) = app.editor.as_mut() else {
        return;
    };
    let Some(v) = &mut app.vivarium else { return };

    let inner = ed.session.preview.inner;
    let parts = &app.vivi_layout.parts;
    match tag {
        CANCEL => {
            close(app);
            return;
        }
        APPLY => {
            let residents = app
                .chars
                .iter()
                .enumerate()
                .filter(|(_, c)| c.affiliation == Affiliation::Vivarium)
                .map(|(i, c)| (i, c.species, c.vivi_x));
            match ed.session.apply(&mut app.vivi_layout, v.cfg.habitat, residents) {
                Ok(feet) => {
                    for (index, (x, y)) in feet {
                        let ch = &mut app.chars[index];
                        ch.vivi_x = x;
                        ch.vivi_y = y;
                        ch.resident = Resident::default();
                    }
                    close(app);
                }
                Err(err) => ed.message(&err),
            }
            return;
        }
        _ => {}
    }
    let value: f64 = unsafe {
        match tag {
            1 | POOL_SIDE => {
                let n: isize = msg_send![sender, selectedSegment];
                n as f64
            }
            CATEGORY => {
                let n: isize = msg_send![sender, indexOfSelectedItem];
                n as f64
            }
            FLIP => {
                let n: isize = msg_send![sender, state];
                n as f64
            }
            TERRAIN..=23 | SCALE | ANGLE | BEAM => msg_send![sender, doubleValue],
            _ => 0.,
        }
    };
    if let Err(err) = ed.session.change(tag, value, parts) {
        if let Some(i) = ed.session.selected.filter(|_| matches!(tag, SCALE | ANGLE)) {
            let inst = &ed.session.draft.instances[i];
            let old = if tag == SCALE {
                inst.scale * 100.
            } else {
                inst.angle_deg
            };
            unsafe {
                let _: () = msg_send![sender,setDoubleValue:old];
            }
        }
        ed.message(err);
        return;
    }
    v.dirty = true;
    match tag {
        TERRAIN..=23 | SCALE | ANGLE | BEAM => {
            let unit = match tag {
                SCALE => "%",
                ANGLE | BEAM => "°",
                _ => "cm",
            };
            for (key, label) in &ed.readouts {
                if *key == tag {
                    label.setStringValue(&ns(&format_value(value, unit)));
                }
                if *key == -1 {
                    label.setStringValue(&ns(&ed.session.dimensions(parts)));
                }
            }
            ed.message("");
            return;
        }
        FLIP => return,
        BG..MATERIAL => v.layer_back = None,
        _ => {}
    }
    ed.rebuild(&app._menu_handler, inner, parts);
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
    ed.rebuild(&app._menu_handler, ed.session.preview.inner, parts);
    v.dirty = true;
    true
}
pub fn dragged(app: &mut AppState, mouse: NSPoint) -> bool {
    let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) else {
        return false;
    };
    if !ed.session.dragged(cage_point(v, mouse), &app.vivi_layout.parts) {
        return false;
    }
    v.dirty = true;
    true
}
pub fn up(app: &mut AppState) -> bool {
    app.editor.as_mut().is_some_and(|ed| ed.session.up())
}
pub fn delete_focused(app: &mut AppState) -> bool {
    let Some(ed) = app.editor.as_mut() else {
        return false;
    };
    if !ed.session.delete_focused() {
        return false;
    }
    ed.rebuild(
        &app._menu_handler,
        ed.session.preview.inner,
        &app.vivi_layout.parts,
    );
    if let Some(v) = &mut app.vivarium {
        v.dirty = true;
    }
    true
}
