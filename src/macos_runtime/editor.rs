//! In-place cage editing. The native utility panel and the cage share one draft.
use super::*;
use crate::vivarium::backdrops::ALL as BACKDROPS;
use crate::vivarium::edit::{self, PX_PER_CM};
use crate::vivarium::layout;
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
const LIB_PAGE: usize = 6;
const CATEGORY: isize = 10;
const PREV: isize = 11;
const NEXT: isize = 12;
const MATERIAL: isize = 100;
const TERRAIN: isize = 20;
const SCALE: isize = 30;
const ANGLE: isize = 31;
const REMOVE: isize = 32;
const FLIP: isize = 33;
const CANCEL: isize = 40;
const APPLY: isize = 41;
const BG: isize = 50;
const BG_PAGE_SIZE: usize = 4;
const BG_PREV: isize = 13;
const BG_NEXT: isize = 14;
const POOL_SIDE: isize = 24;
struct Category {
    ja: &'static str,
    en: &'static str,
    items: &'static [(&'static str, &'static str)],
}
const GROUPS: &[Category] = &[
    Category {
        ja: "浅瀬・陸場",
        en: "Shoreline",
        items: &[
            ("shore_ramp", "上陸台"),
            ("basking_slate", "平石"),
            ("stone_hide_interior", "石のシェルター"),
            ("perch_branch", "登り木"),
        ],
    },
    Category {
        ja: "流木・枝",
        en: "Wood and branches",
        items: &[
            ("fork_support", "二股の支持木"),
            ("long_bough", "渡し枝"),
            ("root_arch", "根のアーチ"),
            ("spider_root", "蜘蛛根"),
            ("mopani_stump", "モパニの切株"),
            ("willow_fork", "柳の二股枝"),
            ("shore_root", "岸辺の根"),
            ("cholla", "チョヤ"),
            ("bark_slab", "流木の板"),
            ("wood1", "流木"),
        ],
    },
    Category {
        ja: "シェルター",
        en: "Shelters",
        items: &[
            ("dinosaur_hide", "恐竜の頭骨"),
            ("buffalo_hide", "角付き頭骨"),
            ("cork_tunnel", "コルクトンネル"),
            ("coconut_hide", "ヤシ殻"),
            ("moss_cave", "苔の洞穴"),
            ("sand_burrow", "砂の穴ぐら"),
            ("half_log", "半割り丸太"),
        ],
    },
    Category {
        ja: "石・足場",
        en: "Rocks and ledges",
        items: &[
            ("slate_steps", "段々岩"),
            ("ochre_ledge", "黄土の岩棚"),
            ("river_rest", "川石"),
            ("stone_bridge", "石橋"),
            ("turtle_raft", "浮き台"),
            ("pebble_cluster", "小石"),
        ],
    },
    Category {
        ja: "植物・小物",
        en: "Plants and dishes",
        items: &[
            ("fern", "シダ"),
            ("desert_grass", "砂漠の草"),
            ("rosette", "ロゼット"),
            ("aloe", "アロエ"),
            ("reed_clump", "アシ"),
            ("moss_pad", "苔"),
            ("leaf_litter", "落ち葉"),
            ("water_dish", "水皿"),
            ("feeding_tile", "餌皿"),
        ],
    },
    Category {
        ja: "照明",
        en: "Lighting",
        items: &[("basking_lamp", "バスキング灯"), ("uvb_tube", "UVB灯")],
    },
];

// Popup index zero lists every placeable prop. Later indices follow GROUPS.
fn picker_ids(
    category: usize,
    parts: &vivarium::PartCatalog,
) -> impl Iterator<Item = &'static str> {
    GROUPS
        .iter()
        .enumerate()
        .filter(move |(index, _)| category == 0 || category == index + 1)
        .flat_map(|(_, group)| group.items)
        .map(|&(id, _)| id)
        .filter(|id| parts.contains_key(*id))
}

pub(super) struct Editor {
    panel: Retained<NSPanel>,
    view: Retained<NSView>,
    mt: MainThreadMarker,
    ja: bool,
    pub draft: vivarium::LayoutConfig,
    original: vivarium::LayoutConfig,
    inherited_bg: String,
    cage_focus: bool,
    pub preview: Rc<vivarium::CageLayout>,
    rendered: vivarium::LayoutConfig,
    selected: Option<usize>,
    armed: Option<String>,
    drag: Option<(f64, f64)>,
    tab: isize,
    category: usize,
    page: usize,
    bg_page: usize,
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
fn jp(ja: bool, a: &'static str, b: &'static str) -> &'static str {
    if ja { a } else { b }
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
        NSButton::buttonWithTitle_target_action(
            &ns(s),
            Some(target),
            Some(objc2::sel!(cageEditAction:)),
            mt,
        )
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
    let art: Retained<PickerArtwork> =
        unsafe { msg_send![PickerArtwork::alloc(mt), initWithFrame: bounds] };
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

fn representative(cfg: &vivarium::LayoutConfig, i: usize) -> usize {
    let g = cfg.instances[i].group;
    cfg.instances
        .iter()
        .position(|o| o.group == g && edit::catalog_id(&o.part))
        .unwrap_or(i)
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
        label(&self.view, self.mt, title, rect(18., y + 22., 186., 18.));
        let output = label(
            &self.view,
            self.mt,
            &format_value(value, unit),
            rect(PANEL_W - 90., y + 22., 72., 18.),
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
        slider.setFrame(rect(MARGIN, y, CONTENT_W, 21.));
        slider.setContinuous(true);
        unsafe {
            let _: () = msg_send![&*slider,setAccessibilityLabel:&*ns(title)];
        }
        self.view.addSubview(&slider);
    }
    fn rebuild(
        &mut self,
        target: &MenuDelegate,
        inner: vivarium::InnerRect,
        parts: &vivarium::PartCatalog,
    ) {
        let ja = self.ja;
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
        seg.setSelectedSegment(self.tab);
        seg.setTag(1);
        unsafe {
            seg.setTarget(Some(target));
            seg.setAction(Some(objc2::sel!(cageEditAction:)));
        }
        self.view.addSubview(&seg);
        match self.tab {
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
                popup.selectItemAtIndex(self.category as isize);
                popup.setTag(CATEGORY);
                unsafe {
                    popup.setTarget(Some(target));
                    popup.setAction(Some(objc2::sel!(cageEditAction:)));
                }
                self.view.addSubview(&popup);
                let ids: Vec<_> = picker_ids(self.category, parts).collect();
                let pages = ids.len().div_ceil(LIB_PAGE).max(1);
                self.page = self.page.min(pages - 1);
                if pages > 1 {
                    button(
                        &self.view,
                        mt,
                        target,
                        PREV,
                        "‹",
                        rect(344., 481., 35., 25.),
                    )
                    .setEnabled(self.page > 0);
                    label(
                        &self.view,
                        mt,
                        &format!("{}/{}", self.page + 1, pages),
                        rect(388., 484., 37., 18.),
                    );
                    button(
                        &self.view,
                        mt,
                        target,
                        NEXT,
                        "›",
                        rect(429., 481., 35., 25.),
                    )
                    .setEnabled(self.page + 1 < pages);
                }
                for (i, id) in ids
                    .iter()
                    .skip(self.page * LIB_PAGE)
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
                        self.armed.as_deref() == Some(*id),
                    );
                }
                if let Some(i) = self.selected {
                    let inst = &self.draft.instances[i];
                    let scale = inst.scale;
                    let angle = inst.angle_deg;
                    let flipped = inst.flip_x;
                    let size = label(
                        &self.view,
                        mt,
                        &self.dimensions(parts),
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
                        103.,
                        angle,
                        -180.,
                        180.,
                        "°",
                    );
                    let title = jp(ja, "左右反転", "Flip horizontally");
                    label(&self.view, mt, title, rect(18., 78., 99., 20.));
                    let flip =
                        NSSwitch::initWithFrame(NSSwitch::alloc(mt), rect(118., 76., 40., 24.));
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
                        rect(164., 74., 153., 29.),
                    );
                }
            }
            1 => {
                if let Some(b) = &self.draft.bank {
                    let sand = b.sand_px.unwrap_or_else(|| {
                        self.draft
                            .substrate
                            .as_ref()
                            .and_then(|s| parts.get(s))
                            .map_or(23, |p| p.dest_h)
                    });
                    let right = b.pool_on_right;
                    let vals = [
                        self.draft.water.depth_px / PX_PER_CM,
                        sand as f64 / PX_PER_CM,
                        b.start_fraction * inner.w as f64 / PX_PER_CM,
                        b.rise_px as f64 / PX_PER_CM,
                    ];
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
                        let _: () = msg_send![&*side, setAccessibilityLabel: &*ns(jp(ja, "水場の位置", "Pool side"))];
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
                button(
                    &self.view,
                    mt,
                    target,
                    BG_PREV,
                    "‹",
                    rect(344., 481., 35., 25.),
                )
                .setEnabled(self.bg_page > 0);
                label(
                    &self.view,
                    mt,
                    &format!("{}/{}", self.bg_page + 1, pages),
                    rect(388., 484., 37., 18.),
                );
                button(
                    &self.view,
                    mt,
                    target,
                    BG_NEXT,
                    "›",
                    rect(429., 481., 35., 25.),
                )
                .setEnabled(self.bg_page + 1 < pages);
                for (slot, backdrop) in BACKDROPS
                    .iter()
                    .skip(self.bg_page * BG_PAGE_SIZE)
                    .take(BG_PAGE_SIZE)
                    .enumerate()
                {
                    let i = self.bg_page * BG_PAGE_SIZE + slot;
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
                    let active = self
                        .draft
                        .background
                        .as_deref()
                        .unwrap_or(&self.inherited_bg)
                        == backdrop.id;
                    style_picker(&b, mt, self.icons.get(backdrop.id), BG_ART_H as f64, active);
                }
            }
        }
        let hint = if self.armed.is_some() {
            jp(
                ja,
                "ケージ内の置きたい位置をクリック",
                "Click in the cage to place the prop",
            )
        } else if self.tab == 0 {
            jp(
                ja,
                "配置済みの素材はドラッグで移動できます。",
                "Drag a placed prop to move it.",
            )
        } else {
            ""
        };
        self.status = Some(label(
            &self.view,
            mt,
            hint,
            rect(MARGIN, 39., CONTENT_W, 33.),
        ));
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
    fn dimensions(&self, parts: &vivarium::PartCatalog) -> String {
        let Some(i) = self.selected else {
            return String::new();
        };
        let inst = &self.draft.instances[i];
        let p = &parts[&inst.part];
        format!(
            "{}   {:.1} × {:.1} cm",
            self.names.get(&inst.part).unwrap_or(&p.name),
            p.dest_w as f64 * inst.scale / PX_PER_CM,
            p.dest_h as f64 * inst.scale / PX_PER_CM
        )
    }
    fn message(&self, s: &str) {
        if let Some(v) = &self.status {
            v.setStringValue(&ns(s));
        }
    }
    pub fn refresh(&mut self, parts: &vivarium::PartCatalog) {
        if self.rendered == self.draft {
            return;
        }
        let same = self.rendered.bank == self.draft.bank
            && self.rendered.substrate == self.draft.substrate;
        let inner = self.preview.inner;
        let mut preview = layout::assemble(
            inner,
            &self.draft,
            parts,
            Some(&self.preview),
            self.preview.bank.as_ref().filter(|_| same),
        );
        if self.draft.bank != self.original.bank {
            let bottom = (inner.y + inner.h) as f64;
            preview.preview_water_floor = Some(
                (0..inner.w)
                    .map(|x| bottom - edit::ground(&self.draft, inner, parts, x as f64 + 0.5))
                    .collect(),
            );
        }
        self.preview = Rc::new(preview);
        self.rendered = self.draft.clone();
    }
    pub fn outline(
        &self,
        fb: &mut vivarium::Framebuffer,
        cfg: &VivariumConfig,
        parts: &vivarium::PartCatalog,
    ) {
        let Some(i) = self.selected else { return };
        let inst = &self.draft.instances[i];
        let pts = edit::corners(layout::instance_pose(
            self.preview.inner,
            inst,
            &parts[&inst.part],
        ));
        for i in 0..4 {
            let px = |(x, y): (f64, f64)| {
                (
                    x * fb.w as f64 / cfg.logical_w as f64,
                    y * fb.h as f64 / cfg.logical_h as f64,
                )
            };
            let (x, y) = px(pts[i]);
            let (u, v) = px(pts[(i + 1) % 4]);
            let n = (x - u).abs().max((y - v).abs()).ceil() as usize;
            for j in 0..n {
                let t = j as f64 / n as f64;
                let a = (x + (u - x) * t).round() as i32;
                let b = (y + (v - y) * t).round() as i32;
                if a >= 0 && b >= 0 && (a as u32) < fb.w && (b as u32) < fb.h {
                    let k = (b as usize * fb.w as usize + a as usize) * 4;
                    fb.rgba[k..k + 4].copy_from_slice(if j / 6 % 2 == 0 {
                        &[255, 255, 255, 255]
                    } else {
                        &[60, 93, 70, 255]
                    });
                }
            }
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
pub fn background(cfg: &mut VivariumConfig, name: &str) {
    cfg.back.kind = if name.is_empty() {
        vivarium::BackKind::Gradient
    } else {
        vivarium::BackKind::Image
    };
    cfg.back.image = name.into();
    cfg.back.opacity = if name.is_empty() { 0. } else { 1. };
}

pub fn open(app: &mut AppState, mt: MainThreadMarker) {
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
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::UtilityWindow,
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
    let preview = app.vivi_layout.cage(inner);
    let parts = &app.vivi_layout.parts;
    let mut draft = app.vivi_layout.current.clone();
    edit::prepare(&mut draft);
    let inherited_bg = v.cfg.back.image.clone();
    let mut icons = HashMap::new();
    let mut names = HashMap::new();
    for category in GROUPS {
        for &(id, name) in category.items {
            let Some(p) = parts.get(id) else { continue };
            names.insert(
                id.into(),
                if ja {
                    name.into()
                } else {
                    p.name.replace(" Interior", "")
                },
            );
            let factor =
                ((PROP_W - 16.) / p.dest_w as f64).min(PROP_ART_H as f64 / p.dest_h as f64);
            let width = (2. * factor * p.dest_w as f64).round().max(1.) as u32;
            let height = (2. * factor * p.dest_h as f64).round().max(1.) as u32;
            let thumbnail = |p: &layout::Part| {
                let raw = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                    p.img_w,
                    p.img_h,
                    p.rgba.as_slice(),
                )
                .unwrap();
                image::imageops::thumbnail(&raw, width, height)
            };
            let mut image = thumbnail(p);
            if let Some(front) = edit::facade(id).and_then(|id| parts.get(id)) {
                image::imageops::overlay(&mut image, &thumbnail(front), 0, 0);
            }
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
    let bg_icon =
        |img: &image::RgbaImage| rgba_to_nsimage(img, bg_w, bg_h, BG_ART_W as f64, BG_ART_H as f64);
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
    let active_bg = draft.background.as_deref().unwrap_or(&inherited_bg);
    let bg_page = BACKDROPS
        .iter()
        .position(|b| b.id == active_bg)
        .unwrap_or(0)
        / BG_PAGE_SIZE;
    let mut ed = Editor {
        panel,
        view,
        mt,
        ja,
        inherited_bg,
        cage_focus: false,
        rendered: draft.clone(),
        original: draft.clone(),
        draft,
        preview,
        selected: None,
        armed: None,
        drag: None,
        tab: if v.cfg.habitat == Habitat::Pond { 1 } else { 0 },
        category: 0,
        page: 0,
        bg_page,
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
    let inner = ed.preview.inner;
    let parts = &app.vivi_layout.parts;
    let ja = ed.ja;
    ed.cage_focus = false;
    match tag {
        CANCEL => {
            close(app);
            return;
        }
        APPLY => {
            if ed.original == ed.draft {
                close(app);
                return;
            }
            ed.refresh(parts);
            let walk = edit::walk_changed(&ed.original, &ed.draft, parts);
            let candidate = if walk {
                Rc::new(layout::assemble(
                    inner,
                    &ed.draft,
                    parts,
                    None,
                    ed.preview.bank.as_ref(),
                ))
            } else {
                ed.preview.clone()
            };
            let old = app.vivi_layout.cage(inner);
            let doors = |c: &vivarium::CageLayout| {
                c.placed
                    .iter()
                    .filter_map(|p| p.shelter_door().map(|door| (p.index, door)))
                    .collect::<Vec<_>>()
            };
            let paths_changed = walk
                || old.waterline != candidate.waterline
                || old.water_bounds != candidate.water_bounds
                || old.lamp != candidate.lamp;
            let doors_changed = doors(&old) != doors(&candidate);
            let landings_changed = old.turtle_landings != candidate.turtle_landings;
            let mut feet = Vec::new();
            for (index, ch) in app
                .chars
                .iter()
                .enumerate()
                .filter(|(_, ch)| ch.affiliation == Affiliation::Vivarium)
            {
                let uses_changed_target = if ch.species == "pond_turtle" {
                    landings_changed
                } else {
                    doors_changed
                };
                if paths_changed || uses_changed_target {
                    let side = |cfg: &vivarium::LayoutConfig| {
                        cfg.bank.as_ref().is_some_and(|b| b.pool_on_right)
                    };
                    let preferred = if side(&ed.original) != side(&ed.draft) {
                        (2 * inner.x + inner.w) as f64 - ch.vivi_x
                    } else {
                        ch.vivi_x
                    };
                    if let Some(foot) =
                        habitat::editor_foothold(&candidate, ch.species, preferred, v.cfg.habitat)
                    {
                        feet.push((index, foot));
                    } else {
                        ed.message(if ch.species == "pond_turtle" {
                            jp(
                                ja,
                                "呼吸と上陸ができる水底を残してください。",
                                "Keep a pool with a reachable breathing spot and bank.",
                            )
                        } else {
                            jp(
                                ja,
                                "歩いて移動できる陸場を残してください。",
                                "Keep a connected dry walking area.",
                            )
                        });
                        return;
                    }
                }
            }
            if let Err(err) = app.vivi_layout.save(&ed.draft, candidate.clone()) {
                ed.message(&format!(
                    "{} ({err})",
                    jp(ja, "保存できませんでした", "Could not save")
                ));
                return;
            }
            for (index, (x, y)) in feet {
                let ch = &mut app.chars[index];
                ch.vivi_x = x;
                ch.vivi_y = y;
                ch.resident = Resident::default();
            }
            close(app);
            return;
        }
        1 => {
            ed.tab = unsafe { msg_send![sender, selectedSegment] };
            ed.armed = None;
        }
        CATEGORY => {
            ed.category = unsafe { msg_send![sender, indexOfSelectedItem] };
            ed.page = 0;
            ed.armed = None;
        }
        POOL_SIDE => {
            let side: isize = unsafe { msg_send![sender, selectedSegment] };
            edit::set_pool_side(&mut ed.draft, inner, parts, side == 1);
        }
        BG_PREV => ed.bg_page = ed.bg_page.saturating_sub(1),
        BG_NEXT => ed.bg_page = (ed.bg_page + 1).min((BACKDROPS.len() - 1) / BG_PAGE_SIZE),
        PREV => {
            ed.page = ed.page.saturating_sub(1);
        }
        NEXT => {
            ed.page += 1;
        }
        MATERIAL.. => {
            if let Some(id) =
                picker_ids(ed.category, parts).nth(ed.page * LIB_PAGE + (tag - MATERIAL) as usize)
            {
                if id == "basking_lamp" && ed.draft.instances.iter().any(|i| i.part == id) {
                    ed.message(jp(
                        ja,
                        "バスキング灯は1灯までです。",
                        "Only one basking lamp can be placed.",
                    ));
                    return;
                }
                ed.armed = if ed.armed.as_deref() == Some(id) {
                    None
                } else {
                    Some(id.into())
                };
                ed.selected = None;
            }
        }
        FLIP => {
            if let Some(index) = ed.selected {
                let state: isize = unsafe { msg_send![sender, state] };
                edit::set_flipped(&mut ed.draft, index, state != 0);
                v.dirty = true;
            }
            return;
        }
        REMOVE => {
            if let Some(i) = ed.selected.take() {
                let group = ed.draft.instances[i].group;
                ed.draft.instances.retain(|o| o.group != group);
            }
            ed.drag = None;
        }
        BG..MATERIAL => {
            let Some(backdrop) = BACKDROPS.get((tag - BG) as usize) else {
                return;
            };
            ed.draft.background = Some(backdrop.id.into());
            v.layer_back = None;
        }
        TERRAIN..=23 | SCALE | ANGLE => {
            let val: f64 = unsafe { msg_send![sender, doubleValue] };
            let (val, unit) = if tag >= SCALE {
                let Some(i) = ed.selected else { return };
                let inst = &ed.draft.instances[i];
                let val = val.round();
                let (scale, angle) = if tag == SCALE {
                    (val / 100., inst.angle_deg)
                } else {
                    (inst.scale, val)
                };
                if !edit::transform(&mut ed.draft, inner, parts, i, None, scale, angle) {
                    let old = if tag == SCALE {
                        ed.draft.instances[i].scale * 100.
                    } else {
                        ed.draft.instances[i].angle_deg
                    };
                    unsafe {
                        let _: () = msg_send![sender,setDoubleValue:old];
                    }
                    ed.message(jp(
                        ja,
                        "この向き・寸法では収まりません。",
                        "This size or angle does not fit.",
                    ));
                    return;
                }
                (val, if tag == SCALE { "%" } else { "°" })
            } else {
                let cm = (val * 10.).round() / 10.;
                edit::terrain(&mut ed.draft, inner, parts, tag - TERRAIN, cm);
                (cm, "cm")
            };
            for (key, label) in &ed.readouts {
                if *key == tag {
                    label.setStringValue(&ns(&format_value(val, unit)));
                }
                if *key == -1 {
                    label.setStringValue(&ns(&ed.dimensions(parts)));
                }
            }
            v.dirty = true;
            return;
        }
        _ => return,
    }
    ed.rebuild(&app._menu_handler, inner, parts);
    v.dirty = true;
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
    let (x, y) = cage_point(v, mouse);
    let inner = ed.preview.inner;
    let parts = &app.vivi_layout.parts;
    let selected = if let Some(id) = ed.armed.take() {
        let Some(i) = edit::add(&mut ed.draft, &id, parts) else {
            return true;
        };
        if !edit::transform(&mut ed.draft, inner, parts, i, Some((x, y)), 1., 0.) {
            ed.draft.instances.truncate(i);
            None
        } else {
            Some(i)
        }
    } else {
        edit::hit(&ed.draft, inner, parts, x, y).map(|i| representative(&ed.draft, i))
    };
    ed.selected = selected;
    ed.cage_focus = selected.is_some();
    ed.drag = selected.map(|i| {
        let o = &ed.draft.instances[i];
        let p = layout::instance_pose(inner, o, &parts[&o.part]);
        (p.left + p.sw / 2. - x, p.top + p.sh - y)
    });
    if selected.is_some() {
        ed.tab = 0;
    }
    ed.rebuild(&app._menu_handler, inner, parts);
    v.dirty = true;
    true
}
pub fn dragged(app: &mut AppState, mouse: NSPoint) -> bool {
    let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) else {
        return false;
    };
    let (Some((dx, dy)), Some(i)) = (ed.drag, ed.selected) else {
        return false;
    };
    let (x, y) = cage_point(v, mouse);
    let inst = &ed.draft.instances[i];
    let (s, a) = (inst.scale, inst.angle_deg);
    edit::transform(
        &mut ed.draft,
        ed.preview.inner,
        &app.vivi_layout.parts,
        i,
        Some((x + dx, y + dy)),
        s,
        a,
    );
    v.dirty = true;
    true
}
pub fn up(app: &mut AppState) -> bool {
    app.editor
        .as_mut()
        .is_some_and(|ed| ed.drag.take().is_some())
}

pub fn backdrop(app: &mut AppState, tag: isize) {
    if let (Some(ed), Some(v)) = (&mut app.editor, &mut app.vivarium) {
        let Some(backdrop) = BACKDROPS.get(tag as usize) else {
            return;
        };
        ed.bg_page = tag as usize / BG_PAGE_SIZE;
        ed.draft.background = Some(backdrop.id.into());
        ed.rebuild(&app._menu_handler, ed.preview.inner, &app.vivi_layout.parts);
        v.layer_back = None;
        v.dirty = true;
    }
}

pub fn delete_focused(app: &mut AppState) -> bool {
    let Some(ed) = app.editor.as_mut() else {
        return false;
    };
    if !ed.cage_focus || ed.tab != 0 {
        return false;
    }
    let Some(i) = ed.selected.take() else {
        return false;
    };
    let group = ed.draft.instances[i].group;
    ed.draft.instances.retain(|o| o.group != group);
    ed.drag = None;
    ed.cage_focus = false;
    ed.rebuild(&app._menu_handler, ed.preview.inner, &app.vivi_layout.parts);
    if let Some(v) = &mut app.vivarium {
        v.dirty = true;
    }
    true
}
