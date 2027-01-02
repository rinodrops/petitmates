#![cfg(target_os = "macos")]
#![allow(non_snake_case, unused_unsafe, deprecated)]

mod editor;
mod tiles;
mod wallpaper;
use vivarium::wallpaper::Scenery;
mod pet_menu;
#[path = "live_runtime.rs"]
mod live_runtime;
use crate::drag_light::DragLight;
use crate::vivarium::drag::{Presented, ResidentDrag, ResidentPose};
use crate::vivarium::habitat::{self, Resident};
use crate::vivarium::transfer::{Destination, Transfer};
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use rand::{Rng, SeedableRng};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, ClassType, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezierPath,
    NSColor, NSEvent, NSEventMask, NSEventModifierFlags, NSFont, NSImage, NSImageView, NSMenu,
    NSMenuDelegate, NSMenuItem, NSPanel, NSScreen, NSStatusBar, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSBundle, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSRunLoop, NSRunLoopMode, NSSize, NSString, NSTimer,
};

use crate::macos_assets::{make_image_view, Anchor, SpriteAssets};
use crate::behavior::{BehaviorContext, BehaviorScript, Dir, Side, State, Surface, SurfaceEdge, Transition};
use crate::config::{make_shared, Config, SharedConfig};
use crate::engine::{advance_anim, vertical_offset};
use crate::manifest;
use crate::demo_behavior::DemoBehavior;
use crate::physics;
use crate::terrestrial_behavior::TerrestrialBehavior;
use crate::sprite_map::{sprite_for_state, sprite_for_turn};
use crate::macos_wm::{self, ScreenInfo, WinInfo};
use crate::vivarium::{self, Affiliation, VivariumConfig, ZOrder};

// ---- FFI ----

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    static NSRunLoopCommonModes: *const std::ffi::c_void;
}

// Private SkyLight symbols, resolved through the CoreGraphics stub (same path
// as iTerm2 / winit). Backdrop blur; no Screen Recording.
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSMainConnectionID() -> *mut AnyObject;
    fn CGSSetWindowBackgroundBlurRadius(
        connection_id: *mut AnyObject,
        window_id: isize,
        radius: i64,
    ) -> i32;
}

use crate::window_tracking::{WinListCache, next_refresh_interval, surface_host_win_id};

// ---- Per-character state ----

/// Snapshot of the values that were passed to Cocoa last tick.
/// Used to skip redundant `swap_sprite` / `setFrameOrigin` calls.
/// `orderWindow` is not skipped while the character is on a window: a key
/// window can climb back in front of a non-activating panel without changing
/// `z_host_id` / `z_above_host_id`.
#[derive(PartialEq)]
struct RenderedState {
    sprite_name:      String,
    mirror:           bool,
    origin:           (f64, f64),
    y_offset:         f64,
    z_host_id:        Option<u32>,
    /// The CGWindowID of the first foreign window above the host in z-order,
    /// or None when the host is already at the front of all foreign windows.
    /// Mirrors Windows' GW_HWNDPREV logic. While hosted, z-order is reapplied
    /// every tick even when this value is unchanged.
    z_above_host_id:  Option<u32>,
}

struct CharState {
    menu_id: usize,
    panel: Retained<NSPanel>,
    /// NSImageView reused for all sprite swaps — only `setImage:` is called per
    /// frame change; `setContentSize` + `setFrameSize` fire only on size change
    /// (state transitions, not within an animation loop).
    image_view: Retained<NSImageView>,
    assets: Rc<SpriteAssets>,
    config: SharedConfig,
    /// Cached effective config: `config.current` with personality applied.
    /// Recomputed only when `params.toml` or `behavior.toml` change is detected
    /// (checked on the window-list refresh boundary, not every tick).
    effective_config: Config,
    behavior: Box<dyn BehaviorScript>,
    support_offset: f64,
    gesture: crate::gesture::Gesture,
    gait: crate::gait::Gait,
    wall_motion: crate::turtle_motion::Wall,
    anim_state: State,
    facing: Dir,
    surface: Surface,
    /// Character position in CG coordinates (origin = screen top-left, Y down).
    /// Used ONLY for Airborne free-flight physics. For the last rendered
    /// position use `last_screen_pos`.
    char_pos: (f64, f64),
    last_tick: Instant,
    /// Original Free Roam state to restore when a transfer is cancelled.
    drag_origin: Option<(State, Surface, (f64, f64))>,
    /// Mouse offset from panel origin in NS coords when dragging; None otherwise.
    drag_offset: Option<(f64, f64)>,
    /// Pending debug forced transition: (target_state, remaining_countdown_secs).
    debug_trigger: Option<(State, f64)>,
    speech_engine: crate::speech::SpeechEngine,
    behavior_engine: crate::anim_trigger::BehaviorEngine,
    /// Active speech bubble state; None when no bubble is shown.
    bubble_state: Option<crate::speech::BubbleState>,
    /// The transparent NSPanel that renders the speech bubble; None when hidden.
    bubble_panel: Option<Retained<NSPanel>>,
    /// Width of the sprite rendered last tick (scaled display pixels).
    /// Used by the resting-overlap nudge to compute the correct at_edge buffer.
    last_sprite_w: f64,
    /// Size of the panel / NSImageView as last sent to Cocoa (width, height).
    /// Cached to avoid redundant `setContentSize` + `setFrameSize` calls.
    display_pose: Option<(String, bool, DragLight, f64)>,
    inset: f64,
    /// Last rendered sprite top-left in CG coordinates (origin = screen top-left, Y down).
    /// Updated every tick (all surfaces). Used for surface-lost fallback and jump trajectory.
    last_screen_pos: (f64, f64),
    /// Snapshot of what was last sent to Cocoa. None on first tick → forces full render.
    last_rendered: Option<RenderedState>,
    light: DragLight,
    drag_moved: bool,
    /// An airborne release plays its reaction on first contact.
    pending_drop: bool,
    landing: bool,
    /// Present when the character is in `PhysicsWorld::Water`; `None` on land.
    aquatic: Option<crate::behavior::AquaticState>,
    /// Saved name, when this animal is one of the named pets.
    pending_traits: Option<crate::vivarium::personality::Traits>,
    pet_name: Option<String>,
    startup_key: Option<String>,
    pet_profile: Option<(&'static str, String)>,
    #[allow(dead_code)]
    species: &'static str,
    resident: Resident,
    affiliation: Affiliation,
    /// Foot position in Vivarium logical pixels (origin top-left, Y down).
    vivi_x: f64,
    vivi_y: f64,
}

impl CharState {
    /// AppKit may assign a new window number after the panel is hidden.
    fn resident_id(&self) -> usize {
        Retained::as_ptr(&self.panel) as usize
    }
}

struct VivariumWindow {
    wallpaper: vivarium::wallpaper::Mode,
    cycle: vivarium::cycle::Cycle,
    temporary_normal: bool,
    shell_hit: std::cell::Cell<Option<(isize, Instant, macos_wm::DesktopSurface)>>,
    transfer: Option<Transfer>,
    drag_start: NSPoint,
    residents: ResidentDrag,
    resident_dirty: bool,
    resident_pointer: Option<(i32, i32)>,
    panel: Retained<NSPanel>,
    image_view: Retained<NSImageView>,
    cfg: VivariumConfig,
    dirty: bool,
    tiles: tiles::Tiles,
    presented: Option<Presented>,
    cage_size: (u32, u32),
    layer_back: Option<vivarium::Framebuffer>,
    layer_glass: Option<Scenery>,
    layer_shelter: Option<vivarium::Framebuffer>,
    frame: Option<vivarium::Framebuffer>,
    layer_prop_front: Option<vivarium::Framebuffer>,
    layers_look: Option<vivarium::LookConfig>,
    layers_layout: Option<vivarium::LayoutConfig>,
    last_water_frame: u64,
    last_blit: Vec<(i32, i32, u32, u32, String, bool, i16, bool)>,
    /// Last CGS backdrop-blur radius actually applied (`None` = not yet).
    backdrop_blur: Option<i64>,
    hover: vivarium::hover::HoverFade,
    interact: Option<ViviInteract>,
    preview_size: Option<(u32, u32)>,
    light: DragLight,
    drawn_light: DragLight,
    drag_moved: bool,
}

#[derive(Clone, Copy)]
enum ViviInteract {
    Move {
        grab: (f64, f64),
        origin: NSPoint,
    },
    Resize {
        edge: u8,
        orig_logical: (u32, u32),
        orig_origin: (f64, f64),
    },
}

// ---- App-wide state (singletons) ----

fn next_pet(app: &AppState, species: &'static str) -> crate::user_config::Spawn {
    let active: Vec<_> = app.chars.iter().filter_map(|character| {
        let (kind, id) = character.pet_profile.as_ref()?;
        (species == *kind).then_some(id.as_str())
    }).collect();
    crate::user_config::load().next_spawn(species, &active)
}

struct AppState {
    library: vivarium::library::LibraryWindow,
    sync: crate::device_sync::Desktop,
    chars: Vec<CharState>,
    bd_assets: Rc<SpriteAssets>,
    pt_assets: Rc<SpriteAssets>,
    lg_assets: Rc<SpriteAssets>,
    bd_config: SharedConfig,
    pt_config: SharedConfig,
    lg_config: SharedConfig,
    _menu_handler: Retained<MenuDelegate>,
    _status_item: Retained<objc2_app_kit::NSStatusItem>,
    _timer: Retained<NSTimer>,
    /// Keep event monitors alive for the lifetime of the app.
    _event_monitors: Vec<Retained<AnyObject>>,
    /// Runtime ID of the pet whose debug menu is currently being shown.
    debug_menu_char: usize,
    /// Target states stored between menu construction and item selection.
    debug_menu_targets: Vec<State>,
    /// Shared by all pets, including while speech is muted.
    last_speech: Option<Instant>,
    speech_cfg: crate::user_config::SpeechConfig,
    speech_tick: Instant,
    /// Font size for speech bubbles (from user.toml).
    font_size: f64,
    /// Character display size in logical pixels (from user.toml `sprite_size`).
    /// Target width. Each pet keeps its current width until safely supported.
    sprite_size: f64,
    /// Resolved display language: "ja" or "en".
    lang: String,
    /// Shared weather cache updated by the background weather thread.
    weather: crate::weather::WeatherHandle,
    /// Weather configuration from user.toml (city/coordinates for menu display).
    weather_cfg: crate::user_config::WeatherConfig,
    /// Reusable window-list cache with tiered refresh schedule.
    win_cache: WinListCache,
    /// fps configured for AC power (from user.toml).
    tick_rate_ac: u32,
    /// fps configured for battery power (from user.toml).
    tick_rate_battery: u32,
    /// Active animation fps (resolved from tick_rate_ac/battery at startup and
    /// updated by the IOKit power-source notification callback). Base timer fires
    /// at 60 Hz; ticks are skipped until 1/tick_rate seconds have elapsed.
    tick_rate: u32,
    /// Track timer drift and reset the time budget after a power change.
    frame_clock: crate::frame_clock::FrameClock,
    vivarium: Option<VivariumWindow>,
    vivi_look: vivarium::LookLoader,
    vivi_layout: vivarium::LayoutLoader,
    editor: Option<editor::Editor>,
}

thread_local! {
    static APP: RefCell<Option<AppState>> = RefCell::new(None);
}

/// IOKit power-source notification callback. Runs on the main thread.
unsafe extern "C" fn power_source_changed(_: *mut std::ffi::c_void) {
    APP.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(app) = b.as_mut() else { return };
        app.tick_rate = if crate::power::on_ac_power() {
            app.tick_rate_ac
        } else {
            app.tick_rate_battery
        }.max(1);
    });
}

// ---- Panel helpers ----

fn make_char_panel(
    sz: NSSize,
    mt: MainThreadMarker,
) -> (Retained<NSPanel>, Retained<NSImageView>) {
    let iv = crate::macos_assets::empty_image_view(sz, mt);
    let panel = unsafe {
        let p = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mt),
            NSRect::new(NSPoint::ZERO, sz),
            NSWindowStyleMask::from_bits_retain(128), // Borderless | NonactivatingPanel
            NSBackingStoreType::Buffered,
            false,
        );
        // Tiny alpha so WindowServer hit-tests the full frame when we accept
        // mouse events. Fully clear pixels otherwise fall through to Finder.
        p.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.01)));
        p.setOpaque(false);
        p.setHasShadow(false);
        p.setLevel(0); // NSNormalWindowLevel — lets other windows occlude the character
        p.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        p.setIgnoresMouseEvents(true);
        p.setAcceptsMouseMovedEvents(true);
        p.setAlphaValue(1.0);
        p.setContentView(Some(&*iv));
        p
    };
    (panel, iv)
}

fn make_vivarium_panel(
    mt: MainThreadMarker,
    cfg: &VivariumConfig,
    si: &ScreenInfo,
) -> (Retained<NSPanel>, Retained<NSImageView>) {
    let (ptw, pth) = cfg.point_size();
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(ptw, pth));
    let iv = make_image_view(&img, mt);
    let panel = unsafe {
        let p = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mt),
            NSRect::new(NSPoint::ZERO, NSSize::new(ptw, pth)),
            NSWindowStyleMask::from_bits_retain(128), // Borderless | NonactivatingPanel
            NSBackingStoreType::Buffered,
            false,
        );
        // Tiny alpha so WindowServer hit-tests the full frame when we accept
        // mouse events. Fully clear pixels otherwise fall through to Finder.
        p.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.01)));
        p.setOpaque(false);
        // Shadow forces an opaque window backing and can hide the accessory
        // status item; character panels stay shadowless for the same reason.
        p.setHasShadow(false);
        apply_vivarium_z(&p, cfg.z_order);
        p.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        p.setIgnoresMouseEvents(true);
        p.setHidesOnDeactivate(false);
        p.setAlphaValue(1.0);
        p.setAcceptsMouseMovedEvents(true);
        p.setContentView(Some(&*iv));
        let ox = cfg.origin_x.unwrap_or((si.width - ptw).max(40.0) * 0.55);
        let oy = cfg.origin_y.unwrap_or(si.dock_height + 48.0);
        p.setFrameOrigin(NSPoint::new(ox, oy));
        p
    };
    (panel, iv)
}

fn apply_vivarium_z(panel: &NSPanel, z: ZOrder) {
    use objc2_core_graphics::{CGWindowLevelForKey, CGWindowLevelKey as Key};

    let level = match z {
        ZOrder::Desktop => {
            let wallpaper = CGWindowLevelForKey(Key::DesktopWindowLevelKey);
            let icons = CGWindowLevelForKey(Key::DesktopIconWindowLevelKey);
            (wallpaper + 1).min(icons - 1)
        }
        ZOrder::Normal => CGWindowLevelForKey(Key::NormalWindowLevelKey),
        ZOrder::Front => CGWindowLevelForKey(Key::FloatingWindowLevelKey),
    } as isize;
    unsafe {
        if panel.level() != level {
            panel.setLevel(level);
        }
    }
}

fn persist_vivi_origin(v: &mut VivariumWindow) {
    let frame = unsafe { v.panel.frame() };
    v.cfg.origin_x = Some(frame.origin.x);
    v.cfg.origin_y = Some(frame.origin.y);
    crate::user_config::write_vivarium_origin(frame.origin.x, frame.origin.y);
}

fn clamp_all_vivi_mates(app: &mut AppState) {
    cancel_transfer(app);
    let Some(v) = &mut app.vivarium else { return };
    v.residents.cancel();
    let inner = vivarium::inner_rect(v.cfg.logical_w, v.cfg.logical_h);
    let cage = app.vivi_layout.cage(inner);
    for ch in &mut app.chars {
        if ch.affiliation == Affiliation::Vivarium {
            if let Some((x, y)) = habitat::foothold(&cage, ch.species, ch.vivi_x) {
                (ch.vivi_x, ch.vivi_y) = (x, y);
            }
            ch.resident = Resident::default();
        }
    }
}

fn try_begin_vivi_interact(app: &mut AppState, mouse: NSPoint) -> bool {
    let (enabled, frame, orig_logical) = {
        let Some(v) = app.vivarium.as_ref() else { return false };
        (v.cfg.enabled && !v.wallpaper.active(), unsafe { v.panel.frame() }, (v.cfg.logical_w, v.cfg.logical_h))
    };
    if !enabled {
        return false;
    }
    if mouse.x < frame.origin.x
        || mouse.x >= frame.origin.x + frame.size.width
        || mouse.y < frame.origin.y
        || mouse.y >= frame.origin.y + frame.size.height
    {
        return false;
    }
    let lx = mouse.x - frame.origin.x;
    let ly = mouse.y - frame.origin.y;
    let edge = vivarium::hit_resize_edges(lx, ly, frame.size.width, frame.size.height, true);
    let interact = if edge != 0 {
        ViviInteract::Resize {
            edge,
            orig_logical,
            orig_origin: (frame.origin.x, frame.origin.y),
        }
    } else {
        ViviInteract::Move {
            grab: (lx, ly),
            origin: frame.origin,
        }
    };
    if let Some(v) = app.vivarium.as_mut() {
        v.drag_moved = false;
        v.preview_size = None;
        v.drag_start = mouse;
        v.interact = Some(interact);
        if edge == 0 && v.cfg.z_order == ZOrder::Normal {
            // An exposed pane accepts a click even if the pointer never moves.
            unsafe { v.panel.orderFrontRegardless(); }
        }
    }
    true
}

fn tick_vivi_interact(app: &mut AppState, mouse: NSPoint) {
    let Some(kind) = app.vivarium.as_ref().and_then(|v| v.interact) else {
        return;
    };
    match kind {
        ViviInteract::Move { grab, .. } => {
            if let Some(v) = app.vivarium.as_mut() {
                unsafe {
                    v.panel.setFrameOrigin(NSPoint::new(mouse.x - grab.0, mouse.y - grab.1));
                }
            }
        }
        ViviInteract::Resize {
            edge,
            orig_logical,
            orig_origin,
        } => {
            let Some(v) = app.vivarium.as_mut() else { return };
            let (scale, grid) = (v.cfg.display_scale, v.cfg.grid);
            let min_w = app
                .vivi_layout
                .current
                .min_logical_w(&app.vivi_layout.parts, orig_logical.0);
            let (nw, nh, ox, oy) = vivarium::resize_from_drag(
                edge,
                mouse.x - v.drag_start.x,
                mouse.y - v.drag_start.y,
                orig_logical.0,
                orig_logical.1,
                orig_origin.0,
                orig_origin.1,
                scale,
                true,
                grid,
                min_w,
                vivarium::MIN_LOGICAL_H,
            );
            if v.preview_size == Some((nw, nh)) {
                return;
            }
            v.preview_size = Some((nw, nh));
            // Keep the committed layers and walkable surfaces until mouse-up.
            set_preview_frame(v, (nw, nh), (ox, oy));
        }
    }
}

fn set_preview_frame(v: &VivariumWindow, size: (u32, u32), origin: (f64, f64)) {
    let sz = NSSize::new(
        size.0 as f64 * v.cfg.display_scale,
        size.1 as f64 * v.cfg.display_scale,
    );
    unsafe {
        let _: () = msg_send![&*v.image_view, setImageScaling: 1isize];
        v.panel
            .setFrame_display(NSRect::new(NSPoint::new(origin.0, origin.1), sz), true);
        let _: () = msg_send![&*v.image_view, setFrameSize: sz];
        v.tiles.layout(sz, v.cfg.backing_scale);
    }
}

fn end_vivi_interact(app: &mut AppState, cancel: bool) {
    let Some(v) = app.vivarium.as_mut() else { return };
    let Some(operation) = v.interact.take() else {
        return;
    };
    let moved = std::mem::take(&mut v.drag_moved);
    if !moved {
        return;
    }
    if let ViviInteract::Resize {
        orig_logical,
        orig_origin,
        ..
    } = operation
    {
        let size = v.preview_size.take().unwrap_or(orig_logical);
        v.resident_dirty = true;
        if cancel || size == orig_logical {
            set_preview_frame(v, orig_logical, orig_origin);
            return;
        }
        let candidate = app.vivi_layout.cage(vivarium::inner_rect(size.0, size.1));
        if app.chars.iter().any(|ch| {
            ch.affiliation == Affiliation::Vivarium
                && habitat::foothold(&candidate, ch.species, ch.vivi_x).is_none()
        }) {
            set_preview_frame(v, orig_logical, orig_origin);
            return;
        }
        if let Err(e) = vivarium::library::Library::resize(size.0, size.1) {
            eprintln!("Cannot save cage dimensions: {e}");
            set_preview_frame(v, orig_logical, orig_origin);
            return;
        }
        (v.cfg.logical_w, v.cfg.logical_h) = size;
        v.dirty = true;
        v.layer_back = None;
        persist_vivi_origin(v);
        clamp_all_vivi_mates(app);
    } else if let ViviInteract::Move { origin, .. } = operation {
        if cancel {
            unsafe {
                v.panel.setFrameOrigin(origin);
            }
        } else if unsafe { v.panel.frame() }.origin != origin {
            persist_vivi_origin(v);
        }
    }
}

fn point_in_ns_rect(frame: NSRect, p: NSPoint) -> bool {
    p.x >= frame.origin.x
        && p.x < frame.origin.x + frame.size.width
        && p.y >= frame.origin.y
        && p.y < frame.origin.y + frame.size.height
}

impl VivariumWindow {
    /// Finder can cover the whole desktop with a single icon window. Only the
    /// explicit lift gesture may look through that window.
    fn desktop_glass_at(&self, mouse: NSPoint, mut front: isize, lift: bool) -> bool {
        use macos_wm::DesktopSurface;
        let cage = self.panel.windowNumber();
        let mt = MainThreadMarker::new().unwrap();
        while front > 0 {
            if front == cage {
                return true;
            }
            if self.cfg.z_order != ZOrder::Desktop || self.temporary_normal {
                break;
            }
            let surface = match self.shell_hit.get() {
                Some((id, at, kind)) if id == front && at.elapsed().as_millis() < 500 => kind,
                _ => {
                    let kind = macos_wm::desktop_surface(front);
                    self.shell_hit.set(Some((front, Instant::now(), kind)));
                    kind
                }
            };
            if surface != DesktopSurface::Shield && !(lift && surface == DesktopSurface::Icons) {
                break;
            }
            front = objc2_app_kit::NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(mouse, front, mt);
        }
        false
    }

    fn update_hover(&mut self, mouse: NSPoint, busy: bool, blur: f64) {
        let panel = &self.panel;
        let before = self.hover.opacity();
        self.hover.update(Instant::now(), &self.cfg, busy, || {
            if !unsafe { panel.isVisible() } || !point_in_ns_rect(unsafe { panel.frame() }, mouse) {
                return false;
            }
            // AppKit skips click-through panels. If both queries hit the same
            // window, nothing interactive covers this point on the glass.
            let hit = |below| unsafe {
                objc2_app_kit::NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
                    mouse,
                    below,
                    MainThreadMarker::new().unwrap(),
                )
            };
            let top = hit(0);
            let cage = panel.windowNumber();
            top == cage || top == hit(cage)
        });
        let opacity = self.hover.opacity();
        if opacity != before {
            unsafe { panel.setAlphaValue(opacity) };
            // The compositor blurs the window underneath even when the glass
            // itself is nearly transparent. This also runs for static cages.
            apply_vivarium_backdrop_blur(self, blur);
        }
    }

    fn resident_point(&self, mouse: NSPoint) -> (i32, i32) {
        let frame = unsafe { self.panel.frame() };
        let x = (mouse.x - frame.origin.x) / frame.size.width;
        let y = 1.0 - (mouse.y - frame.origin.y) / frame.size.height;
        let (w, h) = self.wallpaper.screen_size(self.cage_size);
        self.wallpaper.local(((x * w as f64).floor() as i32, (y * h as f64).floor() as i32))
    }
}

fn handle_cmd_left_down(app: &mut AppState, mouse: NSPoint) -> bool {
    if app.editor.is_some() {
        return false;
    }
    if app.vivarium.as_ref().is_some_and(|v| v.interact.is_some() || v.residents.captured().is_some())
        || app.chars.iter().any(|c| c.drag_offset.is_some())
    {
        return true;
    }
    update_cmd_hit_participation(app);
    for ch in &mut app.chars {
        if ch.light != DragLight::Hover { continue; }
        let frame = ch.sprite_frame();
        let grab = (mouse.x - frame.origin.x, mouse.y - frame.origin.y);
        ch.drag_offset = Some(grab);
        if let Some(v) = app.vivarium.as_mut() {
            ch.drag_origin = Some((ch.anim_state.clone(), ch.surface.clone(), ch.char_pos));
            v.drag_start = mouse;
            v.transfer = Some(Transfer::new(
                ch.resident_id(),
                Affiliation::Desktop,
                (grab.0 / frame.size.width, 1. - grab.1 / frame.size.height),
            ));
        }
        ch.drag_moved = false;
        ch.landing = false;
        ch.anim_state = State::Grabbed;
        ch.surface = Surface::Airborne;
        return true;
    }
    if let Some(v) = &mut app.vivarium {
        if let Some(point) = v.resident_pointer {
            if v.cycle.select(&v.cfg, point) {
                return true;
            }
        }
        if let Some(id) = v.residents.hover {
            v.resident_pointer = None;
            if v.residents.begin(id, v.resident_point(mouse)) {
                let anchor = v.residents.grab_anchor().unwrap();
                v.drag_start = mouse;
                v.transfer = Some(Transfer::new(id, Affiliation::Vivarium, anchor));
                return true;
            }
            return false;
        }
    }
    if !app
        .vivarium
        .as_ref()
        .is_some_and(|v| matches!(v.light, DragLight::Hover | DragLight::Resize(_, false)))
    {
        return false;
    }
    let started = try_begin_vivi_interact(app, mouse);
    if started {
        update_cmd_hit_participation(app);
    }
    started
}

fn pet_pixel_at(ch: &CharState, mouse: NSPoint) -> bool {
    if ch.affiliation != Affiliation::Desktop || !unsafe { ch.panel.isVisible() } {
        return false;
    }
    let frame = ch.sprite_frame();
    if !point_in_ns_rect(frame, mouse) {
        return false;
    }
    let Some(pose) = &ch.last_rendered else {
        return false;
    };
    let Some(rgba) = ch.assets.cage.pixels(&pose.sprite_name) else {
        return false;
    };
    let (w, h) = rgba.dimensions();
    let panel_x = (mouse.x - frame.origin.x) / frame.size.width;
    let panel_y = (mouse.y - frame.origin.y) / frame.size.height;
    let x = ((panel_x * w as f64) as u32).min(w - 1);
    let x = if pose.mirror { w - 1 - x } else { x };
    let y = h - 1 - ((panel_y * h as f64) as u32).min(h - 1);
    rgba.get_pixel(x, y)[3] > 8
}

/// While ⌘ is held over a mate or the cage (or a ⌘-drag is in progress),
/// accept mouse events so Finder / the desktop do not see the drag. Without
/// ⌘, panels stay click-through.
fn update_cmd_hit_participation(app: &mut AppState) {
    let flags = unsafe { NSEvent::modifierFlags_class() };
    let command = flags.contains(NSEventModifierFlags::Command);
    let mouse = unsafe { NSEvent::mouseLocation() };
    let idle = app.editor.is_none()
        && !app.chars.iter().any(|c| c.drag_offset.is_some())
        && !app.vivarium.as_ref().is_some_and(|v| v.interact.is_some() || v.residents.captured().is_some());
    let preview = command && idle;
    let mut candidate = false;
    for ch in &app.chars {
        let over = preview && pet_pixel_at(ch, mouse);
        candidate |= over;
        let accept = over || ch.drag_offset.is_some();
        unsafe {
            if ch.panel.ignoresMouseEvents() == accept {
                ch.panel.setIgnoresMouseEvents(!accept);
            }
        }
    }
    if let Some(v) = &app.vivarium {
        let over = preview && v.cfg.enabled && point_in_ns_rect(unsafe { v.panel.frame() }, mouse)
            && v.wallpaper.contains(v.resident_point(mouse));
        candidate |= over;
        let accept = v.cfg.enabled
            && (app.editor.is_some()
                || v.interact.is_some()
                || v.transfer.is_some()
                || v.residents.captured().is_some()
                || over);
        unsafe {
            if v.panel.ignoresMouseEvents() == accept {
                v.panel.setIgnoresMouseEvents(!accept);
            }
        }
    }
    let mut front = if candidate {
        unsafe {
            objc2_app_kit::NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
                mouse,
                0,
                MainThreadMarker::new().unwrap(),
            )
        }
    } else {
        -1
    };
    if let Some(v) = &mut app.vivarium {
        let busy = command || !idle || v.transfer.is_some();
        v.update_hover(mouse, busy, app.vivi_look.current.blur);
        let lift = command && flags.contains(NSEventModifierFlags::Shift);
        if v.temporary_normal {
            if (!lift && v.interact.is_none() && v.transfer.is_none()) || !v.cfg.enabled || app.editor.is_some() {
                v.temporary_normal = false;
                if app.editor.is_none() {
                    apply_vivarium_z(&v.panel, v.cfg.z_order);
                }
                let behavior = v.panel.collectionBehavior();
                v.panel.setCollectionBehavior(behavior & !NSWindowCollectionBehavior::Stationary);
            }
        } else if lift && idle && v.cfg.enabled && !v.wallpaper.active() && v.cfg.z_order == ZOrder::Desktop
            && point_in_ns_rect(unsafe { v.panel.frame() }, mouse)
            && v.desktop_glass_at(mouse, front, true)
        {
            // Show Desktop otherwise moves the panel aside as soon as it becomes normal.
            let behavior = v.panel.collectionBehavior();
            v.panel.setCollectionBehavior(behavior | NSWindowCollectionBehavior::Stationary);
            apply_vivarium_z(&v.panel, ZOrder::Normal);
            unsafe { v.panel.orderFrontRegardless(); }
            v.temporary_normal = true;
            front = v.panel.windowNumber();
        }
    }
    for ch in &mut app.chars {
        if app
            .vivarium
            .as_ref()
            .and_then(|v| v.transfer)
            .is_some_and(|t| t.moved && t.id == ch.resident_id())
        {
            continue;
        }
        let level = if ch.drag_offset.is_some() {
            if !ch.drag_moved {
                DragLight::Hover
            } else if ch.landing {
                DragLight::Landing
            } else {
                DragLight::Held
            }
        } else if preview
            && !unsafe { ch.panel.ignoresMouseEvents() }
            && ch.panel.windowNumber() == front
        {
            DragLight::Hover
        } else {
            DragLight::Off
        };
        if ch.light != level {
            ch.light = level;
            if let Some(pose) = &ch.last_rendered {
                ch.show_pose(&pose.sprite_name.clone(), pose.mirror);
            }
            update_hover_alpha(&ch.panel, &ch.effective_config, level != DragLight::Off);
        }
    }
    if let Some(v) = &mut app.vivarium {
        let over_cage = preview && v.cfg.enabled && point_in_ns_rect(unsafe { v.panel.frame() }, mouse)
            && v.wallpaper.contains(v.resident_point(mouse)) && v.desktop_glass_at(mouse, front, false);
        v.resident_pointer = over_cage.then(|| v.resident_point(mouse));
        let hover = v.resident_pointer
            .filter(|&p| !vivarium::cycle::Cycle::on_switch(&v.cfg, p))
            .and_then(|p| v.residents.pick(p, v.layer_prop_front.as_ref(), v.layer_shelter.as_ref()));
        v.resident_dirty |= v.residents.hover != hover;
        v.residents.hover = hover;
        let edge = match v.interact {
            Some(ViviInteract::Resize { edge, .. }) => edge,
            None if over_cage && !v.wallpaper.active() && hover.is_none() => {
                let f = unsafe { v.panel.frame() };
                vivarium::hit_resize_edges(
                    mouse.x - f.origin.x,
                    mouse.y - f.origin.y,
                    f.size.width,
                    f.size.height,
                    true,
                )
            }
            _ => 0,
        };
        v.light = if edge != 0 {
            DragLight::Resize(edge, v.drag_moved)
        } else if v.interact.is_some() && v.drag_moved {
            DragLight::Held
        } else if v.interact.is_some() || (over_cage && !v.wallpaper.active() && hover.is_none()) {
            DragLight::Hover
        } else {
            DragLight::Off
        };
    }
    let mut level = app.vivarium.as_ref().map_or(DragLight::Off, |v| v.light);
    if app.chars.iter().any(|c| c.drag_moved)
        || app
            .vivarium
            .as_ref()
            .is_some_and(|v| v.transfer.is_some_and(|t| t.moved))
    {
        level = DragLight::Held;
    } else if app.chars.iter().any(|c| c.light == DragLight::Hover)
        || app
            .vivarium
            .as_ref()
            .is_some_and(|v| v.residents.hover.is_some() || v.residents.captured().is_some())
    {
        level = DragLight::Hover;
    }
    set_drag_cursor(level);
}

/// AppKit did not expose diagonal frame cursors until macOS 15.
fn diagonal_cursor(rising: bool) -> Retained<objc2_app_kit::NSCursor> {
    use objc2_app_kit::NSCursor;
    thread_local! {
        static PAIR: [Retained<NSCursor>; 2] = [false, true].map(|rising| {
            let mut rgba = vec![0; 40 * 40 * 4];
            let ink = |x: i32, y: i32| {
                let y = if rising { 39 - y } else { y };
                let tip = |x, y| x >= 5 && y >= 5 && x + y <= 23;
                tip(x, y) || tip(39 - x, 39 - y)
                    || ((8..=31).contains(&x) && (x - y).abs() <= 2)
            };
            for (i, p) in rgba.chunks_exact_mut(4).enumerate() {
                let (x, y) = (i as i32 % 40, i as i32 / 40);
                if ink(x, y) {
                    p.copy_from_slice(&[0, 0, 0, 255]);
                } else if (-2..=2).any(|a| (-2..=2).any(|b| ink(x + a, y + b))) {
                    p.fill(255);
                }
            }
            let image = rgba_to_nsimage(&rgba, 40, 40, 20., 20.);
            NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &image, NSPoint::new(10., 10.))
        });
    }
    PAIR.with(|pair| pair[rising as usize].clone())
}

fn set_drag_cursor(level: DragLight) {
    use objc2_app_kit::{NSCursor, NSCursorFrameResizeDirections as D, NSCursorFrameResizePosition as P};
    use vivarium::{EDGE_BOTTOM as B, EDGE_LEFT as L, EDGE_RIGHT as R, EDGE_TOP as T};
    thread_local! { static OWNED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    let owned = OWNED.with(|last| last.replace(level != DragLight::Off));
    let cursor = match level {
        DragLight::Off if !owned => return,
        DragLight::Off => NSCursor::arrowCursor(),
        DragLight::Hover => NSCursor::openHandCursor(),
        DragLight::Held | DragLight::Landing => NSCursor::closedHandCursor(),
        DragLight::Resize(edge, _) => {
            if !objc2::available!(macos = 15.0) {
                #[allow(deprecated)]
                if edge.count_ones() == 2 {
                    diagonal_cursor(edge == (L | B) || edge == (R | T))
                } else if edge & (L | R) != 0 {
                    NSCursor::resizeLeftRightCursor()
                } else {
                    NSCursor::resizeUpDownCursor()
                }
            } else {
                let position = match edge {
                    L => P::Left,
                    R => P::Right,
                    T => P::Top,
                    B => P::Bottom,
                    e if e == L | T => P::TopLeft,
                    e if e == R | T => P::TopRight,
                    e if e == L | B => P::BottomLeft,
                    _ => P::BottomRight,
                };
                NSCursor::frameResizeCursorFromPosition_inDirections(position, D::All)
            }
        }
    };
    cursor.set();
}

fn update_transfer(app: &mut AppState, mouse: NSPoint) -> bool {
    let Some(v) = &mut app.vivarium else {
        return false;
    };
    let Some(mut carry) = v.transfer else {
        return false;
    };
    if !carry.moved && mouse == v.drag_start {
        return true;
    }
    let Some(ch) = app
        .chars
        .iter_mut()
        .find(|c| c.resident_id() == carry.id)
    else {
        v.transfer = None;
        return false;
    };
    let frame = unsafe { v.panel.frame() };
    let w = v.cfg.logical_w;
    let h = v.cfg.logical_h;
    let logical = if let Some(fit) = v.wallpaper.fit {
        let (x, y) = v.resident_point(mouse);
        (x as f64 * w as f64 / fit.size.0 as f64, y as f64 * h as f64 / fit.size.1 as f64)
    } else {
        ((mouse.x - frame.origin.x) * w as f64 / frame.size.width,
         (frame.origin.y + frame.size.height - mouse.y) * h as f64 / frame.size.height)
    };
    let visible = v.cfg.enabled
        && point_in_ns_rect(frame, mouse)
        && unsafe {
            let ignored = v.panel.ignoresMouseEvents();
            if ignored {
                v.panel.setIgnoresMouseEvents(false);
            }
            let mt = MainThreadMarker::new().unwrap();
            let at = |below| {
                objc2_app_kit::NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
                    mouse, below, mt,
                )
            };
            let front = at(0);
            let below = if front == ch.panel.windowNumber() {
                at(front)
            } else {
                front
            };
            let visible = v.desktop_glass_at(mouse, below, false);
            if ignored {
                v.panel.setIgnoresMouseEvents(true);
            }
            visible
        };
    let inner = vivarium::inner_rect(w, h);
    let layout = app.vivi_layout.cage(inner);
    let sr = sprite_for_state(&State::Grabbed, ch.facing, &ch.assets.animations);
    let (nw, _) = ch.assets.cage.native_size(&sr.name);
    let offset = (0.5 - carry.anchor.0)
        * vivarium::mate_logical_width(
            nw,
            habitat::body_size(ch.species),
            ch.assets.canonical_width,
        );
    let sx = v.cage_size.0 as f64 / w as f64;
    let sy = v.cage_size.1 as f64 / h as f64;
    v.residents.move_to(v.resident_point(mouse), inner, sx, sy);
    let preferred = v.residents.held_foot_x(sx).unwrap_or(logical.0 + offset);
    let was_inside = !carry.moved || carry.inside();
    carry.update(&v.cfg, &layout, ch.species, logical, visible, preferred);
    v.transfer = Some(carry);
    v.resident_dirty = true;
    if carry.inside() {
        if carry.source == Affiliation::Vivarium {
            unsafe {
                if ch.panel.isVisible() {
                    ch.panel.orderOut(None);
                }
            }
        } else {
            ch.drag_moved = true;
            unsafe {
                ch.panel.setAlphaValue(0.);
            }
        }
    } else {
        let size = ch.assets.size(&sr.name);
        let si = macos_wm::screen_info_raw_full();
        if was_inside {
            macos_wm::list_windows_into(&mut app.win_cache.wins, &si);
        }
        app.win_cache.ticks_until_refresh = 0;
        ch.char_pos = carry.origin_at((mouse.x, si.height - mouse.y), size);
        ch.last_rendered = None;
        ch.drag_moved = true;
        let foot = (ch.char_pos.0 + size.0 / 2., ch.char_pos.1 + size.1);
        ch.landing =
            macos_wm::find_drop_surface(foot.0, foot.1, &app.win_cache.wins, &si).is_some();
        let level = if ch.landing {
            DragLight::Landing
        } else {
            DragLight::Held
        };
        ch.light = level;
        ch.show_pose(&sr.name, sr.mirror);
        ch.set_sprite_origin(ch.char_pos.0, si.height - ch.char_pos.1 - size.1);
        unsafe {
            ch.panel.setAlphaValue(1.);
            ch.panel.orderFront(None);
        }
    }
    true
}

fn cancel_transfer(app: &mut AppState) -> bool {
    let Some(v) = &mut app.vivarium else {
        return false;
    };
    let Some(carry) = v.transfer.take() else {
        return false;
    };
    v.residents.cancel();
    v.resident_dirty = true;
    if let Some(ch) = app
        .chars
        .iter_mut()
        .find(|c| c.resident_id() == carry.id)
    {
        ch.drag_offset = None;
        ch.last_rendered = None;
        ch.drag_moved = false;
        ch.landing = false;
        ch.light = DragLight::Off;
        if let Some((state, surface, pos)) = ch.drag_origin.take() {
            ch.anim_state = state;
            ch.surface = surface;
            ch.char_pos = pos;
            unsafe {
                ch.panel.setAlphaValue(1.);
            }
        } else {
            unsafe {
                if ch.panel.isVisible() {
                    ch.panel.orderOut(None);
                }
            }
        }
    }
    true
}

fn handle_left_dragged(app: &mut AppState, mouse: NSPoint) -> bool {
    if editor::dragged(app, mouse) {
        return true;
    }
    if update_transfer(app, mouse) {
        return true;
    }
    if let Some(v) = app.vivarium.as_mut().filter(|v| v.interact.is_some()) {
        if !v.drag_moved && mouse == v.drag_start {
            return true;
        }
        if !v.drag_moved && v.cfg.z_order == ZOrder::Normal
            && matches!(v.interact, Some(ViviInteract::Resize { .. }))
        {
            // Raise once within the normal level without activating the accessory.
            unsafe { v.panel.orderFrontRegardless(); }
        }
        v.drag_moved = true;
        tick_vivi_interact(app, mouse);
        update_cmd_hit_participation(app);
        return true;
    }
    let Some(drag_idx) = app.chars.iter().position(|c| c.drag_offset.is_some()) else {
        return false;
    };
    let off = app.chars[drag_idx].drag_offset.unwrap();
    let new_ns_x = mouse.x - off.0;
    let new_ns_y = mouse.y - off.1;
    app.chars[drag_idx].set_sprite_origin(new_ns_x, new_ns_y);
    let sz = app.chars[drag_idx].sprite_frame().size;
    let si = macos_wm::screen_info_raw_full();
    app.chars[drag_idx].char_pos = (new_ns_x, si.height - new_ns_y - sz.height);
    let foot_x = new_ns_x + sz.width / 2.0;
    let foot_y = si.height - new_ns_y;
    let wins: &[WinInfo] = &app.win_cache.wins;
    let in_snap = macos_wm::find_drop_surface(foot_x, foot_y, wins, &si).is_some();
    app.chars[drag_idx].drag_moved = true;
    app.chars[drag_idx].landing = in_snap;
    update_cmd_hit_participation(app);
    true
}

fn handle_left_up(app: &mut AppState) -> bool {
    if editor::up(app) {
        return true;
    }
    if let Some(carry) = app.vivarium.as_ref().and_then(|v| v.transfer) {
        if !carry.moved || macos_wm::escape_pressed() {
            return cancel_transfer(app);
        }
        let point = unsafe { NSEvent::mouseLocation() };
        update_transfer(app, point);
        let v = app.vivarium.as_mut().unwrap();
        let Some(carry) = v.transfer.take() else {
            return true;
        };
        v.residents.cancel();
        v.resident_dirty = true;
        let Some(ch) = app
            .chars
            .iter_mut()
            .find(|c| c.resident_id() == carry.id)
        else {
            return true;
        };
        match carry.destination {
            Destination::Cage(Some(foot)) if carry.moved => {
                house_pet(ch, foot);
                return true;
            }
            Destination::Cage(_) => {
                v.transfer = Some(carry);
                cancel_transfer(app);
                return true;
            }
            Destination::Desktop if carry.source == Affiliation::Vivarium => {
                return_to_desktop(ch);
                ch.anim_state = State::Grabbed;
                ch.drag_offset = Some((0., 0.));
            }
            Destination::Desktop => {}
        }
        ch.drag_origin = None;
        ch.last_rendered = None;
    }
    if app.vivarium.as_ref().is_some_and(|v| v.interact.is_some()) {
        end_vivi_interact(app, macos_wm::escape_pressed());
        update_cmd_hit_participation(app);
        return true;
    }
    let Some(drag_idx) = app.chars.iter().position(|c| c.drag_offset.is_some()) else {
        return false;
    };
    app.chars[drag_idx].drag_offset = None;
    app.chars[drag_idx].drag_moved = false;
    app.chars[drag_idx].landing = false;

    let si = macos_wm::screen_info_raw_full();
    let wins = macos_wm::list_windows(&si);
    let cfg = app.chars[drag_idx].config.lock().unwrap().current.clone();
    let ch = &mut app.chars[drag_idx];

    // Use the same visible pose as the drag preview, excluding the glow.
    let size = ch.sprite_frame().size;
    let (fw, fh) = (size.width, size.height);
    let foot_x = ch.char_pos.0 + fw / 2.0;
    let foot_y = ch.char_pos.1 + fh;

    let new_surface = macos_wm::find_drop_surface(foot_x, foot_y, &wins, &si);
    ch.pending_drop = new_surface.is_none();
    match new_surface {
        Some(surf) => {
            let ctx = BehaviorContext {
                state: &ch.anim_state,
                surface: &surf,
                elapsed_secs: 0.0,
                config: &cfg,
                rng01: 0.0,
                surface_progress: 0.5,
                facing: ch.facing,
                at_edge: false,
                surface_edge_info: SurfaceEdge::None,
                jump_target: None,
                attract_target: None,
            };
            let new_anim = ch.behavior.on_landed(&ctx);
            let stand_anchor = ch.assets.anchor("s-stand")
                .unwrap_or(Anchor { x: 0.0, y: 0.0 });
            let stand_h = ch.assets.dimensions("s-stand")
                .map(|sz| sz.height)
                .unwrap_or(fh);
            let snap_y = match &surf {
                Surface::WindowTop { win_id, .. } =>
                    macos_wm::find_win(*win_id, &wins).map(|w| w.y),
                Surface::Desktop { .. } => Some(si.floor_y()),
                _ => None,
            };
            if let Some(surface_y) = snap_y {
                ch.char_pos = (foot_x - fw / 2.0, surface_y - stand_h + stand_anchor.y);
            }
            ch.surface = surf;
            ch.anim_state = ch.behavior_engine.state_after_drop(new_anim);
        }
        None => {
            let (w, h) = ch.assets.size("s-jump");
            ch.char_pos = (foot_x - w / 2., foot_y - h);
            ch.surface = Surface::Airborne;
            ch.anim_state = State::Falling { vx: 0.0, vy: 0.0, shocked: 0.0 };
        }
    }
    update_cmd_hit_participation(app);
    true
}

/// iTerm2-style window-server blur. `radius` is points; 0 clears it.
fn apply_vivarium_backdrop_blur(v: &mut VivariumWindow, blur: f64) {
    let blur = if v.wallpaper.active() || v.hover.opacity() < 1.0 { 0.0 } else { blur };
    let radius = blur.round().clamp(0.0, 100.0) as i64;
    if v.backdrop_blur == Some(radius) {
        return;
    }
    unsafe {
        let wid: isize = msg_send![&*v.panel, windowNumber];
        if wid == 0 {
            return;
        }
        let conn = CGSMainConnectionID();
        if conn.is_null() {
            return;
        }
        let _ = CGSSetWindowBackgroundBlurRadius(conn, wid, radius);
    }
    v.backdrop_blur = Some(radius);
}

fn write_premul_rgba(dst: &mut [u8], rgba: &[u8], n: usize) {
    if rgba.len() < n * 4 || dst.len() < n * 4 {
        return;
    }
    for i in 0..n {
        let o = i * 4;
        let a = rgba[o + 3] as u16;
        dst[o] = ((rgba[o] as u16 * a) / 255) as u8;
        dst[o + 1] = ((rgba[o + 1] as u16 * a) / 255) as u8;
        dst[o + 2] = ((rgba[o + 2] as u16 * a) / 255) as u8;
        dst[o + 3] = rgba[o + 3];
    }
}

fn rgba_to_nsimage(rgba: &[u8], w: u32, h: u32, pt_w: f64, pt_h: f64) -> Retained<NSImage> {
    unsafe {
        let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(pt_w, pt_h));
        let cls = objc2::runtime::AnyClass::get(c"NSBitmapImageRep").expect("NSBitmapImageRep");
        let alloc: *mut AnyObject = msg_send![cls, alloc];
        let cs = NSString::from_str("NSCalibratedRGBColorSpace");
        let planes: *mut *mut u8 = std::ptr::null_mut();
        let rep: *mut AnyObject = msg_send![alloc,
            initWithBitmapDataPlanes: planes
            pixelsWide: w as isize
            pixelsHigh: h as isize
            bitsPerSample: 8isize
            samplesPerPixel: 4isize
            hasAlpha: true
            isPlanar: false
            colorSpaceName: &*cs
            bytesPerRow: (w * 4) as isize
            bitsPerPixel: 32isize
        ];
        // alloc/init is +1; wrap so addRepresentation's retain is the only leftover.
        if let Some(rep) = Retained::from_raw(rep) {
            let data: *mut u8 = msg_send![&*rep, bitmapData];
            if !data.is_null() {
                let n = (w as usize) * (h as usize);
                write_premul_rgba(std::slice::from_raw_parts_mut(data, n * 4), rgba, n);
            }
            let _: () = msg_send![&*rep, setSize: NSSize::new(pt_w, pt_h)];
            let _: () = msg_send![&*img, addRepresentation: &*rep];
        }
        img
    }
}

fn switch_library_cage(app: &mut AppState, id: u64) -> std::io::Result<()> {
    end_vivi_interact(app, true);
    if app.editor.as_ref().is_some_and(|ed| ed.session.modified()) {
        return Err(std::io::Error::other(if app.lang == "ja" {
            "編集中の配置を確定またはキャンセルしてから切り替えてください。"
        } else {
            "Apply or cancel the editor changes before switching."
        }));
    }
    let Some(v) = &app.vivarium else {
        return Err(std::io::Error::other("Cage window unavailable"));
    };
    let residents = app
        .chars
        .iter()
        .enumerate()
        .filter(|(_, ch)| ch.affiliation == Affiliation::Vivarium)
        .map(|(i, ch)| {
            (
                i,
                ch.species,
                ch.pet_name.as_deref().unwrap_or(ch.species),
                ch.vivi_x,
            )
        });
    let next = vivarium::library::Switch::prepare(id, &v.cfg, &app.lang, residents)?;
    cancel_transfer(app);
    if app.editor.is_some() {
        editor::close(app);
    }
    let v = app.vivarium.as_mut().unwrap();
    v.cfg = next.config;
    v.cycle = Default::default();
    v.residents.cancel();
    v.layer_back = None;
    v.dirty = true;
    app.vivi_layout = next.layout;
    for (i, (x, y)) in next.feet {
        let ch = &mut app.chars[i];
        ch.vivi_x = x;
        ch.vivi_y = y;
        ch.resident = Resident::default();
    }
    Ok(())
}

fn present_vivarium(app: &mut AppState) {
    let residents = app
        .chars
        .iter()
        .filter(|ch| ch.affiliation == Affiliation::Vivarium)
        .map(|ch| {
            (
                ch.species,
                ch.pet_name.as_deref().unwrap_or(ch.species),
                ch.vivi_x,
            )
        });
    if let Some((active, changed)) = app.sync.tick(
        &app.lang,
        app.vivarium.as_ref().map(|_|&app.vivi_layout.parts),
        app.editor.as_ref().is_some_and(|e| e.session.modified())
            || app
                .vivarium
                .as_ref()
                .is_some_and(|v| v.interact.is_some() || v.transfer.is_some()),
        residents,
    ) {
        if let Some(id) = active {
            if let Err(e) = switch_library_cage(app, id) {
                app.sync.error(&e)
            }
        }
        if changed {
            app.library.reply(Ok(()));
        }
    }
    if let Some(id) = app.library.requested() {
        let result = switch_library_cage(app, id);
        app.library.reply(result);
    }
    editor::poll(app);
    if app.vivi_look.reload_if_changed() {
        if let Some(v) = app.vivarium.as_mut() {
            if !v.layers_look.as_ref().is_some_and(|old| old.raster_eq(&app.vivi_look.current)) {
                v.dirty = true;
            }
        }
    }
    if app.editor.is_none() && app.vivi_layout.reload_if_changed() {
        clamp_all_vivi_mates(app);
        if let Some(v) = app.vivarium.as_mut() {
            v.dirty = true;
            v.layer_back = None;
        }
    }
    if app.vivarium.as_ref().is_some_and(|v| {
        v.cfg.enabled
            && v.transfer.is_some()
            && (v.cfg.backing_scale - unsafe { v.panel.backingScaleFactor() }.max(1.)).abs() > 0.01
    }) {
        cancel_transfer(app);
    }
    if let Some(v) = app.vivarium.as_mut() {
        let idle = v.interact.is_none() && v.transfer.is_none() && app.editor.is_none()
            && !v.temporary_normal && v.residents.captured().is_none();
        if idle {
            v.refresh_wallpaper();
        }
        v.wallpaper.queue(crate::user_config::take_zoom(), None);
        if idle && v.wallpaper.apply_pending(&mut v.cfg) {
            // Keep the saved bottom-left corner fixed as the glass grows.
            let origin = unsafe { v.panel.frame() }.origin;
            apply_vivarium_z(&v.panel, v.cfg.z_order);
            set_preview_frame(v, (v.cfg.logical_w, v.cfg.logical_h), (origin.x, origin.y));
            v.residents.cancel();
            v.dirty = true;
            v.layer_back = None;
        }
        let backing = unsafe { v.panel.backingScaleFactor() }.max(1.0);
        if !v.wallpaper.active() && (v.cfg.backing_scale - backing).abs() > 0.01 {
            v.residents.cancel();
            v.cfg.backing_scale = backing;
            v.dirty = true;
            v.layer_back = None;
        }
    }
    let Some(mut cfg) = app.vivarium.as_ref().map(|v| v.cfg.clone()) else {
        return;
    };
    if !cfg.enabled {
        if let Some(v) = app.vivarium.as_mut() {
            unsafe { v.panel.orderOut(None) };
        }
        return;
    }
    let (pw, ph) = cfg.pixel_size();
    let (ptw, pth) = app.vivarium.as_ref().and_then(|v| v.wallpaper.fit)
        .map_or_else(|| cfg.point_size(), |f| (f.screen.0 as f64 / cfg.backing_scale, f.screen.1 as f64 / cfg.backing_scale));
    let sx = pw as f64 / cfg.logical_w.max(1) as f64;
    let sy = ph as f64 / cfg.logical_h.max(1) as f64;
    if let Some(v) = &mut app.vivarium {
        let lit = v.cycle.lamps_on();
        let controls = v.resident_pointer.is_some() && app.editor.is_none();
        v.resident_dirty |= v.cycle.update(&cfg, controls, app.lang == "ja");
        if lit != v.cycle.lamps_on() {
            v.layer_back = None;
            v.resident_dirty = true;
        }
    }
    let has_mates = app.chars.iter().any(|c| c.affiliation == Affiliation::Vivarium);
    if !has_mates {
        if let Some(vivi) = app.vivarium.as_ref() {
            if !vivi.dirty && !vivi.resident_dirty && vivi.drawn_light == vivi.light {
                return;
            }
        }
    }
    let look = app.vivi_look.current.clone();
    let layout = app
        .editor
        .as_ref()
        .map_or(&app.vivi_layout.current, |e| &e.session.draft)
        .clone();
    vivarium::library::apply_background(&mut cfg, &layout);
    let inner = vivarium::inner_rect(cfg.logical_w, cfg.logical_h);
    let cage = if let Some(e) = &mut app.editor {
        e.session.refresh(&app.vivi_layout.parts);
        e.session.scene()
    } else {
        app.vivi_layout.cage(inner)
    };
    if let Some(v) = app.vivarium.as_mut() {
        apply_vivarium_backdrop_blur(v, look.blur);
    }
    let t_sec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let mut blit_key = Vec::new();
    for ch in &app.chars {
        if ch.affiliation != Affiliation::Vivarium {
            continue;
        }
        let sr = ch.gesture.sprite(crate::gesture::Scene::Cage, ch.facing)
            .unwrap_or_else(|| ch.resident.sprite(ch.facing, ch.assets.animations.get("walk")));
        let (nsw, nsh) = ch.assets.cage.native_size(&sr.name);
        if nsh < 1.0 {
            continue;
        }
        let (dw, dh) = vivarium::mate_dest_size(
            nsw,
            nsh,
            habitat::body_size(ch.species),
            ch.assets.canonical_width,
            cfg.display_scale,
            cfg.backing_scale,
        );
        let foot_y = ch.resident.drawing_foot(&cage, ch.vivi_x, ch.vivi_y, ch.facing, t_sec);
        let angle = ch.resident.walking_angle(&cage, ch.vivi_x);
        let px = (ch.vivi_x * sx - dw as f64 / 2.0).round() as i32;
        let py = (foot_y * sy - dh as f64).round() as i32;
        blit_key.push((px, py, dw, dh, sr.name.to_string(), sr.mirror, angle.deg(), ch.resident.behind_shelter()));
    }
    let layers_ok = app.vivarium.as_ref().is_some_and(|v| {
        v.layer_back.is_some()
            && v.cage_size == (pw, ph)
            && v.layers_look.as_ref().is_some_and(|old| old.glass_eq(&look))
            && v.layers_layout.as_ref().is_some_and(|old| old == &layout)
    });
    let water_frame = if layout.water.alpha > 0 { (t_sec * 8.0) as u64 } else { 0 };
    let skip = app.vivarium.as_ref().is_some_and(|v| !v.resident_dirty && v.last_water_frame == water_frame && v.light == v.drawn_light)
        && !app.vivarium.as_ref().map(|v| v.dirty).unwrap_or(true)
        && layers_ok
        && app.vivarium.as_ref().map(|v| v.last_blit == blit_key).unwrap_or(false);
    if skip {
        return;
    }

    let mut mate_pix = Vec::new();
    for ch in &app.chars {
        if ch.affiliation != Affiliation::Vivarium {
            continue;
        }
        let sr = ch.gesture.sprite(crate::gesture::Scene::Cage, ch.facing)
            .unwrap_or_else(|| ch.resident.sprite(ch.facing, ch.assets.animations.get("walk")));
        let (nsw, nsh) = ch.assets.cage.native_size(&sr.name);
        if nsh < 1.0 {
            continue;
        }
        let (dw, dh) = vivarium::mate_dest_size(
            nsw,
            nsh,
            habitat::body_size(ch.species),
            ch.assets.canonical_width,
            cfg.display_scale,
            cfg.backing_scale,
        );
        let foot_y = ch.resident.drawing_foot(&cage, ch.vivi_x, ch.vivi_y, ch.facing, t_sec);
        let angle = ch.resident.walking_angle(&cage, ch.vivi_x);
        let Some((sw, sh, rgba, fx, fy)) =
            ch.assets.cage.cage_rgba(&sr.name, sr.mirror, dw, dh, angle)
        else {
            continue;
        };
        let offset = sr.foot_offset(&ch.assets.feet, nsw, dw as f64);
        let fx = ch.resident.grip_x(dw, sr.mirror).unwrap_or(fx);
        let (fx, fy) = (fx + offset * angle.rad().cos(), fy + offset * angle.rad().sin());
        let px = (ch.vivi_x * sx - fx).round() as i32;
        let py = (foot_y * sy - fy).round() as i32;
        mate_pix.push(ResidentPose {
            id: ch.resident_id(),
            x: px,
            y: py,
            w: sw,
            h: sh,
            rgba,
            behind: ch.resident.behind_shelter(),
            pivot: (fx, fy),
            foot_x: ch.vivi_x,
        });
    }
    let parts = &app.vivi_layout.parts;
    if let Some(vivi) = app.vivarium.as_mut() {
        let rebuild = vivi.layer_back.is_none()
            || vivi.cage_size != (pw, ph)
            || !vivi.layers_look.as_ref().is_some_and(|old| old.glass_eq(&look))
            || !vivi.layers_layout.as_ref().is_some_and(|old| old == &layout);
        if rebuild {
            let (mut back, glass) = match &mut app.editor {
                Some(e) => {
                    let (back, glass) = e.session.layers(&cfg, &look);
                    (back, Scenery::Glass(glass))
                }
                None => Scenery::bake(&cfg, vivi.wallpaper.fit, &look, &cage, &app.vivi_layout),
            };
            let lit = app.editor.as_ref().map_or_else(|| vivi.cycle.lamps_on(), |e| !e.session.night);
            let (prop_back, shelter, prop_front) = vivarium::bake_prop_layers(&cfg, &cage, parts, lit);
            vivarium::over_layer(&mut back, &prop_back);
            if let Some(e) = &app.editor {
                e.session.paint_thermal(&mut back, &cfg, parts);
            }
            vivi.layer_back = Some(back);
            vivi.layer_glass = Some(glass);
            vivi.layer_shelter = shelter;
            vivi.layer_prop_front = prop_front;
            vivi.frame = Some(prop_back);
            vivi.layers_look = Some(look.clone());
            vivi.layers_layout = Some(layout.clone());
        }
        let mut poses = vivi.residents.frame(
            mate_pix,
            vivi.resident_pointer.filter(|&p| !vivarium::cycle::Cycle::on_switch(&cfg, p)),
            vivi.layer_prop_front.as_ref(),
            vivi.layer_shelter.as_ref(),
        );
        if vivi.resident_pointer.is_some() && !vivi.wallpaper.active() {
            if vivi.residents.hover.is_some() {
                vivi.light = DragLight::Off;
            } else if !matches!(vivi.light, DragLight::Resize(..)) {
                vivi.light = DragLight::Hover;
            }
        }
        if let Some(t) = vivi.transfer.filter(|t| t.moved) {
            if !t.inside() {
                poses.retain(|p| p.id != t.id);
            }
            if let Some(ch) = app
                .chars
                .iter()
                .find(|c| c.resident_id() == t.id)
            {
                let sr = sprite_for_state(&State::Grabbed, ch.facing, &ch.assets.animations);
                if let Some(mut p) = t.incoming(
                    &cfg,
                    ch.species,
                    &ch.assets.cage,
                    ch.assets.canonical_width,
                    &sr.name,
                    sr.mirror,
                ) {
                    vivi.residents.light_pose(&mut p, DragLight::Held);
                    poses.push(p);
                }
            }
        }
        let mates = poses.iter().map(ResidentPose::blit).collect::<Vec<_>>();
        let reusable = app.editor.is_none() && vivi.transfer.is_none() && vivi.light == DragLight::Off;
        let previous = vivi.presented.as_ref().filter(|p| {
            reusable && !rebuild && !vivi.dirty && !vivi.resident_dirty
                && p.light == vivi.light && p.origin == (0, 0)
        });
        let mut regions = vivarium::damage::changes(
            previous, &poses, &cage, vivi.layer_back.as_ref().unwrap(), (sx, sy),
        );
        vivi.resident_dirty = false;
        let fb = vivi.frame.as_mut().unwrap();
        for &clip in &regions {
            vivarium::compose_into(
                fb,
                &cfg,
                &look,
                vivi.layer_back.as_ref().unwrap(),
                vivi.layer_glass.as_ref().unwrap().glass(),
                vivi.layer_shelter.as_ref(),
                vivi.layer_prop_front.as_ref(),
                &cage,
                &mates,
                t_sec,
                vivi.light,
                clip,
            );
            // The inspector previews its own lighting without changing the live cycle.
            if app.editor.is_none() {
                vivi.cycle.finish(fb, clip);
            }
        }
        if let Some(t) = vivi.transfer {
            t.mark_foothold(fb, &cfg);
        }
        vivi.drawn_light = vivi.light;
        if let Some(e) = &app.editor {
            e.session.outline(fb, &cfg, parts);
        }
        let fb = vivi.layer_glass.as_mut().unwrap().update(fb, &vivi.cycle, &mut regions);
        let sz = NSSize::new(ptw, pth);
        if !vivi.tiles.present(&vivi.image_view, fb, &regions, sz, cfg.backing_scale) {
            vivi.dirty = true;
            vivi.presented = None;
            return;
        }
        vivi.presented = reusable.then_some(Presented { origin: (0, 0), light: vivi.light, poses });
        vivi.cage_size = (pw, ph);
        unsafe {
            let cur = vivi.panel.frame().size;
            if vivi.preview_size.is_none()
                && ((cur.width - sz.width).abs() > 0.5 || (cur.height - sz.height).abs() > 0.5)
            {
                vivi.panel.setContentSize(sz);
                let _: () = msg_send![&*vivi.image_view, setFrameSize: sz];
                vivi.tiles.layout(sz, cfg.backing_scale);
            }
            if vivi.dirty && app.editor.is_none() && !vivi.temporary_normal {
                apply_vivarium_z(&vivi.panel, cfg.z_order);
            }
        }
        vivi.last_water_frame = water_frame;
        vivi.last_blit = blit_key;
        vivi.dirty = false;
    }
}

fn put_in_cage(app: &mut AppState, history: Option<&vivarium::startup::History>) {
    cancel_transfer(app);
    let Some(v) = &app.vivarium else { return };
    let inner = vivarium::inner_rect(v.cfg.logical_w, v.cfg.logical_h);
    let cage = app.vivi_layout.cage(inner);
    let mut entered = false;
    for ch in &mut app.chars {
        if ch.affiliation == Affiliation::Vivarium {
            continue;
        }
        let bank = app.vivi_layout.current.bank.as_ref();
        let foot = match history {
            Some(history) => history.startup_foot(ch.startup_key.as_deref(), ch.species, &v.cfg, &cage, bank),
            None => vivarium::startup::foothold(ch.species, &v.cfg, &cage, bank),
        };
        if let Some(foot) = foot {
            entered = true;
            house_pet(ch, foot);
        }
    }
    if entered && history.is_none() { pet_menu::show_cage(app); }
    if let Some(v) = app.vivarium.as_mut() {
        v.dirty = true;
    }
}

fn house_pet(ch: &mut CharState, (x, y): (f64, f64)) {
    ch.drag_origin = None;
    ch.pending_drop = false;
    ch.drag_moved = false;
    ch.landing = false;
    ch.last_rendered = None;
    ch.light = DragLight::Off;
    (ch.vivi_x, ch.vivi_y) = (x, y);
    ch.resident = Resident::default();
    if ch.affiliation != Affiliation::Vivarium {
        vivarium::startup::remember(ch.startup_key.as_deref(), Affiliation::Vivarium);
    }
    ch.affiliation = Affiliation::Vivarium;
    ch.drag_offset = None;
    ch.aquatic = None;
    unsafe {
        // The cage takes over immediately. AppKit's automatic hide can
        // otherwise block the main thread during repeated transfers.
        let behavior = ch.panel.animationBehavior();
        ch.panel.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
        ch.panel.orderOut(None);
        ch.panel.setAnimationBehavior(behavior);
        ch.panel.setAlphaValue(1.);
        if let Some(bp) = &ch.bubble_panel {
            bp.orderOut(None);
        }
    }
    ch.bubble_state = None;
}

fn return_to_desktop(ch: &mut CharState) {
    vivarium::startup::remember(ch.startup_key.as_deref(), Affiliation::Desktop);
    ch.affiliation = Affiliation::Desktop;
    ch.aquatic = None;
    ch.surface = Surface::Airborne;
    ch.anim_state = State::Falling {
        vx: 0.0,
        vy: 0.0,
        shocked: 0.0,
    };
    unsafe { ch.panel.orderFront(None) };
}

fn let_all_out(app: &mut AppState, si: &ScreenInfo) {
    cancel_transfer(app);
    if let Some(v) = &mut app.vivarium { v.residents.cancel(); }
    if let Some(v) = &app.vivarium {
        for ch in &mut app.chars {
            if ch.affiliation == Affiliation::Vivarium {
                pet_menu::release_at(ch, v, si);
            }
        }
    }
    if let Some(v) = app.vivarium.as_mut() {
        v.dirty = true;
    }
}

fn tick_vivarium_chars(app: &mut AppState, dt: f64) {
    let Some(v) = app.vivarium.as_ref().filter(|v| v.cfg.enabled) else { return };
    let inner = vivarium::inner_rect(v.cfg.logical_w, v.cfg.logical_h);
    let cage = app.vivi_layout.cage(inner);
    let daylight = v.cycle.daylight();
    let mut rng = rand::rng();
    for ch in &mut app.chars {
        if ch.affiliation == Affiliation::Vivarium
            && v.residents.captured() != Some(ch.resident_id())
        {
            ch.resident.effects = ch.behavior_engine.vivarium_effects();
            ch.resident.dragon_motion(ch.species == "bearded_dragon" && ch.assets.dragon_motion);
            ch.resident.turtle_motion(ch.species == "pond_turtle" && ch.assets.turtle_motion);
            ch.resident.distance_driven = ch.assets.animations.get("walk").is_some_and(crate::manifest::AnimationDef::distance_driven);
            ch.resident.tick(
                ch.species,
                &cage,
                &mut ch.vivi_x,
                &mut ch.vivi_y,
                &mut ch.facing,
                dt,
                daylight,
                &mut rng,
            );
            let ready = ch.assets.gestures
                && ch.resident.gesture_ready(ch.species, &cage, ch.vivi_x, ch.vivi_y, daylight);
            if ready && ch.assets.dragon_motion {
                ch.gesture.prepare_alert(true, ch.resident.resting_pose());
            }
            ch.gesture.advance(ch.species, crate::gesture::Scene::Cage, ch.facing, dt,
                ready, 0.5 + ch.resident.effects.curiosity);
        } else if ch.affiliation == Affiliation::Vivarium {
            ch.gesture.cancel();
        }
    }
}

/// The panel may include transparent padding. Keep all placement and hit
/// testing in the original sprite frame.
impl CharState {
    fn speech_frame(&self) -> NSRect {
        let mut rect = self.sprite_frame();
        if self.drag_offset.is_none() { rect.origin.x += self.support_offset; }
        rect
    }

    fn sprite_frame(&self) -> NSRect {
        let mut r = unsafe { self.panel.frame() };
        r.origin.x += self.inset;
        r.origin.y += self.inset;
        r.size.width -= 2. * self.inset;
        r.size.height -= 2. * self.inset;
        r
    }

    fn set_sprite_origin(&self, x: f64, y: f64) {
        unsafe {
            self.panel
                .setFrameOrigin(NSPoint::new(x - self.inset, y - self.inset))
        }
    }

    fn show_pose(&mut self, name: &str, mirror: bool) {
        let density = unsafe { self.panel.backingScaleFactor() }.max(1.);
        if self
            .display_pose
            .as_ref()
            .is_some_and(|(n, m, l, d)| n == name && *m == mirror && *l == self.light && *d == density)
        {
            return;
        }
        let Some(base) = self.assets.image(name, mirror) else {
            return;
        };
        let origin = self.sprite_frame().origin;
        let mut size = unsafe { base.size() };
        let mut pad = 0.;
        let mut lit = None;
        if self.light != DragLight::Off {
            if let Some(src) = self.assets.cage.pixels(name) {
                let (w, h) = (
                    (size.width * density).round() as u32,
                    (size.height * density).round() as u32,
                );
                let mut rgba = vivarium::scale_rgba_triangle(&src, src.width(), src.height(), w, h);
                if mirror {
                    rgba = vivarium::mirror_rgba(&rgba, w, h);
                }
                let border = crate::drag_light::padding(w, h);
                pad = border as f64 / density;
                size.width += 2. * pad;
                size.height += 2. * pad;
                let foot = crate::drag_light::carried_foot(w, h);
                let pixels = crate::drag_light::decorate(&rgba, w, h, self.light, foot);
                lit = Some(rgba_to_nsimage(
                    &pixels,
                    w + 2 * border,
                    h + 2 * border,
                    size.width,
                    size.height,
                ));
            }
        }
        unsafe {
            self.image_view.setImage(Some(lit.as_ref().unwrap_or(&base)));
            if self.panel.frame().size != size || self.inset != pad {
                self.inset = pad;
                self.panel.setFrame_display(
                    NSRect::new(NSPoint::new(origin.x - pad, origin.y - pad), size),
                    false,
                );
                let _: () = msg_send![&*self.image_view, setFrameSize: size];
            }
        }
        self.display_pose = Some((name.to_owned(), mirror, self.light, density));
    }
}

// ---- Speech bubble rendering ----

const BUBBLE_PADDING: f64 = 12.0;
const BUBBLE_CORNER:  f64 = 8.0;
const BUBBLE_TAIL_H:  f64 = 10.0;
const BUBBLE_TAIL_W:  f64 = 14.0;
const BUBBLE_MAX_W:   f64 = 240.0;
const BUBBLE_MIN_W:   f64 = 60.0;
const BUBBLE_MARGIN:  f64 = 8.0;

/// Render speech text into an `NSImage` shaped as a rounded-rect speech bubble.
///
/// `tail_at_bottom` — the tail points downward when the bubble sits *above* the
/// character and upward when it sits *below*.
fn make_bubble_image(text: &str, tail_at_bottom: bool, font_size: f64) -> Retained<NSImage> {
    unsafe {
        use objc2::runtime::AnyClass;

        let ns_text = NSString::from_str(text);
        let font    = NSFont::systemFontOfSize(font_size);
        // NSMutableParagraphStyle: word-wrap mode
        let para_cls = AnyClass::get(c"NSMutableParagraphStyle").unwrap();
        let para: *mut AnyObject = msg_send![para_cls, new];
        let _: () = msg_send![para, setLineBreakMode: 0u64]; // NSLineBreakByWordWrapping = 0
        let text_color = NSColor::colorWithWhite_alpha(0.15, 1.0);

        // Build NSDictionary of text attributes via msg_send.
        let dict_cls = AnyClass::get(c"NSMutableDictionary").unwrap();
        let attrs: *mut AnyObject = msg_send![dict_cls, new];
        let _: () = msg_send![attrs, setObject: &*font       forKey: &*NSString::from_str("NSFont")];
        let _: () = msg_send![attrs, setObject: para         forKey: &*NSString::from_str("NSParagraphStyle")];
        let _: () = msg_send![attrs, setObject: &*text_color forKey: &*NSString::from_str("NSForegroundColor")];

        // Build NSMutableAttributedString.
        let mas_cls = AnyClass::get(c"NSMutableAttributedString").unwrap();
        let ms: *mut AnyObject = msg_send![mas_cls, alloc];
        let ms: *mut AnyObject = msg_send![ms, initWithString: &*ns_text];
        // NSRange expects UTF-16 code unit count, not UTF-8 byte count.
        let full_range = objc2_foundation::NSRange::new(0, ns_text.len_utf16());
        let _: () = msg_send![ms, setAttributes: attrs range: full_range];

        // Measure text.
        let constraint = NSSize::new(BUBBLE_MAX_W - BUBBLE_PADDING * 2.0, 1000.0);
        let bounds: NSRect = msg_send![
            ms,
            boundingRectWithSize: constraint
            options: 1u64
            context: std::ptr::null_mut::<AnyObject>()
        ];
        let text_w = bounds.size.width.ceil().max(1.0);
        let text_h = bounds.size.height.ceil().max(1.0);

        let bubble_w = (text_w + BUBBLE_PADDING * 2.0).max(BUBBLE_MIN_W);
        let bubble_h = text_h + BUBBLE_PADDING * 2.0;
        let total_h  = bubble_h + BUBBLE_TAIL_H;

        // Y origin of the body in the image (NS coords = Y-up from bottom).
        let body_y = if tail_at_bottom { BUBBLE_TAIL_H } else { 0.0 };

        let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(bubble_w, total_h));
        img.lockFocus();

        // Build a single combined outer-contour path (rounded rect + tail) so
        // that fill and stroke are applied uniformly to the whole shape.  This
        // eliminates the visible seam line at the rect/tail junction and gives
        // the tail sides the same border as the rest of the bubble.
        //
        // Both branches trace the outer contour counter-clockwise (CCW) in NS
        // Y-up coordinates, which keeps the shape interior on the left.
        let cx = bubble_w / 2.0;
        let r  = BUBBLE_CORNER;
        let outer = NSBezierPath::bezierPath();

        if tail_at_bottom {
            // Start at right tail base, go CCW around the whole shape.
            outer.moveToPoint(NSPoint::new(cx + BUBBLE_TAIL_W / 2.0, BUBBLE_TAIL_H));
            outer.lineToPoint(NSPoint::new(bubble_w - r, BUBBLE_TAIL_H));
            // Bottom-right arc: 270° → 0°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(bubble_w - r, BUBBLE_TAIL_H + r)
                radius: r  startAngle: 270.0_f64  endAngle: 0.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(bubble_w, BUBBLE_TAIL_H + bubble_h - r));
            // Top-right arc: 0° → 90°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(bubble_w - r, BUBBLE_TAIL_H + bubble_h - r)
                radius: r  startAngle: 0.0_f64  endAngle: 90.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(r, BUBBLE_TAIL_H + bubble_h));
            // Top-left arc: 90° → 180°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(r, BUBBLE_TAIL_H + bubble_h - r)
                radius: r  startAngle: 90.0_f64  endAngle: 180.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(0.0, BUBBLE_TAIL_H + r));
            // Bottom-left arc: 180° → 270°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(r, BUBBLE_TAIL_H + r)
                radius: r  startAngle: 180.0_f64  endAngle: 270.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(cx - BUBBLE_TAIL_W / 2.0, BUBBLE_TAIL_H));
            outer.lineToPoint(NSPoint::new(cx, 0.0));
            // closePath draws back to the start (right tail base).
        } else {
            // tail_at_top: start at right tail base, go CCW.
            outer.moveToPoint(NSPoint::new(cx + BUBBLE_TAIL_W / 2.0, bubble_h));
            outer.lineToPoint(NSPoint::new(cx, bubble_h + BUBBLE_TAIL_H));
            outer.lineToPoint(NSPoint::new(cx - BUBBLE_TAIL_W / 2.0, bubble_h));
            outer.lineToPoint(NSPoint::new(r, bubble_h));
            // Top-left arc: 90° → 180°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(r, bubble_h - r)
                radius: r  startAngle: 90.0_f64  endAngle: 180.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(0.0, r));
            // Bottom-left arc: 180° → 270°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(r, r)
                radius: r  startAngle: 180.0_f64  endAngle: 270.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(bubble_w - r, 0.0));
            // Bottom-right arc: 270° → 0°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(bubble_w - r, r)
                radius: r  startAngle: 270.0_f64  endAngle: 0.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(bubble_w, bubble_h - r));
            // Top-right arc: 0° → 90°, CCW
            let _: () = msg_send![&*outer,
                appendBezierPathWithArcWithCenter: NSPoint::new(bubble_w - r, bubble_h - r)
                radius: r  startAngle: 0.0_f64  endAngle: 90.0_f64  clockwise: false];
            outer.lineToPoint(NSPoint::new(cx + BUBBLE_TAIL_W / 2.0, bubble_h));
        }
        outer.closePath();

        // Fill then stroke the single combined path — no seam at the junction.
        let bg = NSColor::colorWithWhite_alpha(1.0, 0.93);
        bg.setFill();
        outer.fill();
        NSColor::colorWithWhite_alpha(0.70, 0.7).setStroke();
        outer.setLineWidth(0.5);
        outer.stroke();

        // Text.
        let text_rect = NSRect::new(
            NSPoint::new(
                (bubble_w - text_w) / 2.0,
                body_y + (bubble_h - text_h) / 2.0,
            ),
            NSSize::new(text_w, text_h),
        );
        let _: () = msg_send![
            ms,
            drawWithRect: text_rect
            options: 1u64
            context: std::ptr::null_mut::<AnyObject>()
        ];
        img.unlockFocus();
        img
    }
}

/// Create or update the speech-bubble `NSPanel` for a character.
///
/// `char_ns_frame` — the character panel's frame in NS (Cocoa) screen coords.
fn show_bubble(
    existing: Option<&Retained<NSPanel>>,
    text: &str,
    font_size: f64,
    char_ns_frame: NSRect,
    si: &ScreenInfo,
    mt: MainThreadMarker,
) -> Retained<NSPanel> {
    // Choose placement: above the character if space allows, else below.
    let est_h = 60.0 + BUBBLE_TAIL_H;
    let tail_at_bottom =
        char_ns_frame.origin.y + char_ns_frame.size.height + est_h + BUBBLE_MARGIN < si.height;

    let img    = make_bubble_image(text, tail_at_bottom, font_size);
    let img_sz = unsafe { img.size() };

    let cx       = char_ns_frame.origin.x + char_ns_frame.size.width / 2.0;
    let bubble_x = (cx - img_sz.width / 2.0).max(0.0).min(si.width - img_sz.width);
    let bubble_y = if tail_at_bottom {
        char_ns_frame.origin.y + char_ns_frame.size.height + BUBBLE_MARGIN
    } else {
        char_ns_frame.origin.y - img_sz.height - BUBBLE_MARGIN
    };

    let origin = NSPoint::new(bubble_x, bubble_y);

    if let Some(p) = existing {
        unsafe {
            p.setContentSize(img_sz);
            p.setContentView(Some(&*make_image_view(&img, mt)));
            p.setFrameOrigin(origin);
        }
        p.clone()
    } else {
        unsafe {
            let p = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mt),
                NSRect::new(origin, img_sz),
                NSWindowStyleMask::from_bits_retain(128),
                NSBackingStoreType::Buffered,
                false,
            );
            p.setBackgroundColor(Some(&NSColor::clearColor()));
            p.setOpaque(false);
            p.setHasShadow(false);
            // Level 0 = NSNormalWindowLevel, same as the character panel.
            // The tick loop repositions the bubble just above the character
            // panel each frame via orderWindow:Above:relativeTo:.
            p.setLevel(0);
            p.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            p.setIgnoresMouseEvents(true);
            p.setAlphaValue(1.0);
            p.setContentView(Some(&*make_image_view(&img, mt)));
            p.orderFront(None);
            p
        }
    }
}

// ---- Status item ----

/// Returns a human-readable location string for the status menu info item.
fn status_location_label(
    cfg: &crate::user_config::WeatherConfig,
    geo: &crate::weather::GeoStatus,
    ja: bool,
) -> String {
    use crate::weather::GeoStatus;
    let body = if let Some(city) = &cfg.city {
        let suffix = match geo {
            GeoStatus::Ok          => " \u{2713}",  // ✓
            GeoStatus::Resolving   => if ja { " 解決中..." } else { " resolving..." },
            GeoStatus::NotFound    => if ja { " 見つかりません" } else { " not found" },
            GeoStatus::Unavailable => if ja { " 利用不可" } else { " unavailable" },
        };
        format!("{}{}", city, suffix)
    } else if let (Some(lat), Some(lon)) = (cfg.latitude, cfg.longitude) {
        format!("{:.2}\u{00b0}, {:.2}\u{00b0}", lat, lon)
    } else {
        (if ja { "未設定" } else { "not configured" }).to_string()
    };
    format!("\u{1f4cd} {}", body)  // 📍
}

fn bundled_app() -> bool {
    unsafe {
        NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string() == "jp.emotiongraphics.petitmates")
            .unwrap_or(false)
    }
}

fn make_status_item(
    handler: &MenuDelegate,
    mt: MainThreadMarker,
    lang: &str,
    weather_cfg: &crate::user_config::WeatherConfig,
) -> Retained<objc2_app_kit::NSStatusItem> {
    unsafe {
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(-2.0); // NSSquareStatusItemLength
        // Show first. `setAutosaveName` restores Control Center visibility and
        // can hide the item (and make `button` nil) before we set the icon.
        // Unpackaged `cargo run` has no bundle id — skip autosave so it does
        // not share the Release app's Control Center slot.
        let (): () = msg_send![&*item, setVisible: true];
        if bundled_app() {
            let autosave_name = NSString::from_str("PetitMates");
            let (): () = objc2::msg_send![&*item, setAutosaveName: &*autosave_name];
            let (): () = msg_send![&*item, setVisible: true];
        }
        if let Some(btn) = item.button(mt) {
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("lizard.fill"),
                None,
            ) {
                img.setTemplate(true);
                btn.setImage(Some(&img));
            }
        }
        refresh_status_menu(&item, handler, mt, lang, weather_cfg);
        item
    }
}

fn refresh_status_menu(
    item: &objc2_app_kit::NSStatusItem,
    handler: &MenuDelegate,
    mt: MainThreadMarker,
    lang: &str,
    weather_cfg: &crate::user_config::WeatherConfig,
) {
    let ja = lang == "ja";
    unsafe {
        let menu = NSMenu::init(NSMenu::alloc(mt));
        // Disable auto-enable so menuWillOpen: has full manual control.
        let (): () = unsafe { objc2::msg_send![&*menu, setAutoenablesItems: false] };

        let submenu = |parent: &NSMenu, title: &str| {
            let sub = NSMenu::new(mt);
            sub.setAutoenablesItems(false);
            let entry = NSMenuItem::new(mt);
            entry.setTitle(&NSString::from_str(title));
            entry.setSubmenu(Some(&sub));
            parent.addItem(&entry);
            sub
        };
        pet_menu::sections(&menu, handler, ja, false, [true; 3]);
        let _: () = msg_send![&*menu, setDelegate: handler];
        menu.addItem(&NSMenuItem::separatorItem(mt));
        let settings = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mt),
            &NSString::from_str(if ja { "設定…" } else { "Settings…" }),
            Some(objc2::sel!(openSettings:)),
            &NSString::from_str(""),
        );
        let (): () = unsafe { objc2::msg_send![&*settings, setTarget: handler] };
        let (): () = unsafe { objc2::msg_send![&*settings, setTag: 2_isize] };
        menu.addItem(&settings);
        let sync = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mt),
            &NSString::from_str(if ja {
                "同期状況…"
            } else {
                "Sync Status…"
            }),
            Some(objc2::sel!(openSyncStatus:)),
            &NSString::from_str(""),
        );
        sync.setTarget(Some(handler));
        menu.addItem(&sync);
        if crate::update::enabled() {
            for (tag, label, action) in [
                (701, crate::update::title(ja), objc2::sel!(checkUpdate:)),
                (702, crate::update::auto_title(ja).into(), objc2::sel!(toggleUpdate:)),
            ] {
                let entry = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mt), &NSString::from_str(&label), Some(action), &NSString::from_str(""),
                );
                entry.setTarget(Some(handler));
                entry.setTag(tag);
                menu.addItem(&entry);
            }
        }

        menu.addItem(&NSMenuItem::separatorItem(mt));

        // Non-interactive info items: location and weather (shown only when
        // weather fetching is enabled). Titles are refreshed in menuWillOpen:.
        if weather_cfg.enabled {
            let weather_menu = submenu(&menu, if ja { "天気" } else { "Weather" });
            let _: () = msg_send![&*weather_menu, setDelegate: handler];
            let initial_geo = if weather_cfg.latitude.is_some() && weather_cfg.longitude.is_some() {
                crate::weather::GeoStatus::Ok
            } else {
                crate::weather::GeoStatus::Resolving
            };
            let loc_str = status_location_label(weather_cfg, &initial_geo, ja);
            let location_item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mt),
                &NSString::from_str(&loc_str),
                None,
                &NSString::from_str(""),
            );
            let (): () = unsafe { objc2::msg_send![&*location_item, setEnabled: false] };
            let (): () = unsafe { objc2::msg_send![&*location_item, setTag: 10_isize] };
            weather_menu.addItem(&location_item);

            let weather_item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mt),
                &NSString::from_str("\u{2500}"),  // ─ placeholder, updated in menuWillOpen:
                None,
                &NSString::from_str(""),
            );
            let (): () = unsafe { objc2::msg_send![&*weather_item, setEnabled: false] };
            let (): () = unsafe { objc2::msg_send![&*weather_item, setTag: 11_isize] };
            weather_menu.addItem(&weather_item);

            menu.addItem(&NSMenuItem::separatorItem(mt));
        }

        let about = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mt),
            &NSString::from_str(if ja { "Petit Mates について" } else { "About Petit Mates" }),
            Some(objc2::sel!(orderFrontStandardAboutPanel:)),
            &NSString::from_str(""),
        );
        menu.addItem(&about);
        menu.addItem(&NSMenuItem::separatorItem(mt));

        let quit = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mt),
            &NSString::from_str(if ja { "終了" } else { "Quit" }),
            Some(objc2::sel!(terminate:)),
            &NSString::from_str("q"),
        );
        menu.addItem(&quit);
        item.setMenu(Some(&menu));
    }
}

// ---- Asset directory ----

pub fn char_dir_for(name: &str) -> Option<PathBuf> {
    let rel = format!("assets/{name}");
    let bundle_path = unsafe {
        let bundle = NSBundle::mainBundle();
        bundle
            .resourceURL()
            .and_then(|base| {
                let r = NSString::from_str(&rel);
                base.URLByAppendingPathComponent(&r)
            })
            .and_then(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .filter(|p| p.exists())
    };
    if let Some(p) = bundle_path {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?;
    exe.parent()?
        .join(format!("../../assets/{name}"))
        .canonicalize()
        .ok()
}

// ---- Position persistence ----

/// Create one character, place it in a startup-drop position, and return
/// the fully initialised `CharState`.  Caller is responsible for pushing it
/// into `AppState::chars`.
/// Compute the effective config (base `params.toml` values with the
/// character's current personality applied on top).
fn compute_effective_config(
    config: &SharedConfig,
    engine: &crate::anim_trigger::BehaviorEngine,
) -> Config {
    let mut cfg = config.lock().unwrap().current.clone();
    crate::config::apply_personality(&mut cfg, &engine.personality());
    cfg
}

fn assets_for_species(
    _species: &str,
    base: &Rc<SpriteAssets>,
    width: f64,
    coat: Option<crate::coat::Coat>,
) -> Rc<SpriteAssets> {
    base.styled(width, coat)
}

fn spawn_char(assets: Rc<SpriteAssets>, config: SharedConfig, si: &ScreenInfo, mt: MainThreadMarker, demo: bool, spawn: crate::user_config::Spawn) -> CharState {
    let char_name = spawn.species;
    let (start_cx, start_cy) = physics::startup_drop(&si.physics_screen(), assets.size("s-stand").0, si.menu_bar_height);
    let init_sz = assets.dimensions("s-stand").expect("s-stand.png missing");
    let (panel, image_view) = make_char_panel(init_sz, mt);
    unsafe {
        // The first desktop render orders the panel after affiliation is resolved.
        panel.setFrameOrigin(NSPoint::new(start_cx, si.height - start_cy - init_sz.height));
    }
    let behavior_engine = {
        let behavior_data = crate::anim_trigger::load(char_name);
        let watch_path = char_dir_for(char_name).map(|d| d.join("behavior.toml"));
        let engine = crate::anim_trigger::BehaviorEngine::for_pet(&spawn, behavior_data, &assets.animations);
        if let Some(p) = watch_path { engine.with_personality_path(p) } else { engine }
    };
    let speech_engine = crate::speech::SpeechEngine::new(crate::speech::load(char_name));
    let effective_config = compute_effective_config(&config, &behavior_engine);
    CharState {
        panel,
        image_view,
        assets,
        config,
        effective_config,
        behavior: if demo {
            Box::new(DemoBehavior::new()) as Box<dyn crate::behavior::BehaviorScript>
        } else {
            Box::new(TerrestrialBehavior::new())
        },
        support_offset: 0.,
        gesture: Default::default(),
        gait: Default::default(),
        wall_motion: Default::default(),
        anim_state: State::Falling { vx: 0.0, vy: 0.0, shocked: 0.0 },
        facing: Dir::Left,
        surface: Surface::Airborne,
        char_pos: (start_cx, start_cy),
        last_tick: Instant::now(),
        drag_origin: None,
        drag_offset: None,
        debug_trigger: None,
        speech_engine,
        behavior_engine,
        bubble_state: None,
        bubble_panel: None,
        last_sprite_w: 150.0,
        display_pose: None,
        inset: 0.,
        last_screen_pos: (start_cx, start_cy),
        last_rendered: None,
        light: DragLight::Off,
        drag_moved: false,
        pending_drop: false,
        landing: false,
        aquatic: None,
        menu_id: crate::vivarium::pet_menu::new_id(),
        pending_traits: None,
        pet_name: spawn.name,
        startup_key: None,
        pet_profile: spawn.profile_id.map(|id| (char_name, id)),
        species: char_name,
        resident: Resident::default(),
        affiliation: Affiliation::Desktop,
        vivi_x: 0.0,
        vivi_y: 0.0,
    }
}

// ---- Menu action delegate ----

define_class!(
    // SAFETY:
    // - The superclass NSObject does not have any subclassing requirements.
    // - `MenuDelegate` does not implement `Drop`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct MenuDelegate;

    // SAFETY: `NSObjectProtocol` has no additional safety requirements.
    unsafe impl NSObjectProtocol for MenuDelegate {}

    unsafe impl NSMenuDelegate for MenuDelegate {}

    impl MenuDelegate {
        /// Refresh cage visibility, preferences, and weather when the menu opens.
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, menu: &NSMenu) {
            APP.with(|cell| {
                let b = cell.borrow();
                let Some(app) = b.as_ref() else { return };
                let ja = app.lang == "ja";
                unsafe {
                    let visible = app.vivarium.as_ref().is_some_and(|v| v.cfg.enabled);
                    if let Some(item) = menu.itemWithTag(20) { item.setState(visible as isize); }
                    if let Some(item) = menu.itemWithTag(22) { item.setEnabled(visible); }
                    if let Some(item) = menu.itemWithTag(23) {
                        wallpaper::refresh_menu(&item, app, self);
                    }
                    if let Some(item) = menu.itemWithTag(701) {
                        item.setTitle(&NSString::from_str(&crate::update::title(ja)));
                        item.setEnabled(crate::update::idle());
                    }
                    if let Some(item) = menu.itemWithTag(702) {
                        item.setState(crate::update::automatic() as isize);
                    }
                    // Tags 10 (location) and 11 (weather) are the info items.
                    let loc_item: Option<&NSMenuItem> = msg_send![menu, itemWithTag: 10_isize];
                    if let Some(item) = loc_item {
                        let geo = app.weather.geo_status();
                        let title = status_location_label(&app.weather_cfg, &geo, ja);
                        let (): () = msg_send![item, setTitle: &*NSString::from_str(&title)];
                    }

                    let wx_item: Option<&NSMenuItem> = msg_send![menu, itemWithTag: 11_isize];
                    if let Some(item) = wx_item {
                        let title = if let Some(info) = app.weather.get() {
                            let (emoji, cat) = match info.category {
                                crate::weather::WeatherCategory::Sunny  =>
                                    ("\u{2600}\u{fe0f}",  if ja { "晴れ" } else { "Sunny" }),
                                crate::weather::WeatherCategory::Cloudy =>
                                    ("\u{26c5}",           if ja { "曇り" } else { "Cloudy" }),
                                crate::weather::WeatherCategory::Rainy  =>
                                    ("\u{1f327}\u{fe0f}", if ja { "雨" }  else { "Rainy" }),
                                crate::weather::WeatherCategory::Snowy  =>
                                    ("\u{1f328}\u{fe0f}", if ja { "雪" }  else { "Snowy" }),
                            };
                            format!("{} {}, {:.1}\u{00b0}C", emoji, cat, info.temp_c)
                        } else {
                            "\u{2500}".to_string()  // ─
                        };
                        let (): () = msg_send![item, setTitle: &*NSString::from_str(&title)];
                    }

                    // Tag 2: Settings… vs Open Settings File (Option held while menu is open).
                    let flags: NSEventModifierFlags =
                        unsafe { msg_send![NSEvent::class(), modifierFlags] };
                    let option = flags.contains(NSEventModifierFlags::Option);
                    let settings_item: Option<&NSMenuItem> = msg_send![menu, itemWithTag: 2_isize];
                    if let Some(item) = settings_item {
                        let title = if option {
                            if ja { "設定ファイルを開く" } else { "Open Settings File" }
                        } else if ja {
                            "設定…"
                        } else {
                            "Settings…"
                        };
                        let (): () = msg_send![item, setTitle: &*NSString::from_str(title)];
                    }
                }
            });
        }

        #[unsafe(method(addMenuPet:))]
        fn add_menu_pet(&self, sender: &NSMenuItem) {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    pet_menu::add(app, sender.tag(), self.mtm());
                }
            });
        }

        /// Open the settings window or user.toml in the editor when Option is held.
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: &AnyObject) {
            let flags: NSEventModifierFlags =
                unsafe { msg_send![NSEvent::class(), modifierFlags] };
            if flags.contains(NSEventModifierFlags::Option) {
                crate::user_config::open_in_editor();
            } else {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.sync.open_settings(&app.lang);
                    }
                });
            }
        }

        #[unsafe(method(editVivarium:))]
        fn edit_vivarium(&self, _sender: &AnyObject) {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    editor::open(app, self.mtm());
                }
            });
        }

        #[unsafe(method(checkUpdate:))]
        fn check_update(&self, _sender: &AnyObject) {
            crate::update::action(false, update_ja());
        }

        #[unsafe(method(toggleUpdate:))]
        fn toggle_update(&self, _sender: &AnyObject) {
            crate::update::action(true, update_ja());
        }

        #[unsafe(method(openSyncStatus:))]
        fn open_sync_status(&self, _sender: &AnyObject) {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Err(e) = app.sync.open(&app.lang) {
                        eprintln!("Cannot open Sync Status: {e}");
                    }
                }
            });
        }

        #[unsafe(method(openCageLibrary:))]
        fn open_library(&self, _sender: &AnyObject) {
            APP.with(|cell| {
                let mut state = cell.borrow_mut();
                if let Some(app) = state.as_mut() {
                    if let Err(e) = app.library.open(&app.lang) {
                        eprintln!("Cannot open cage library: {e}");
                    }
                }
            });
        }

        #[unsafe(method(selectWallpaper:))]
        fn select_wallpaper(&self, sender: &NSMenuItem) {
            let id = sender.representedObject()
                .and_then(|item| item.downcast_ref::<NSString>().map(|s| s.to_string()));
            APP.with(|cell| {
                let mut state = cell.borrow_mut();
                let Some(app) = state.as_mut().filter(|a| a.editor.is_none()) else { return };
                end_vivi_interact(app, true);
                cancel_transfer(app);
                if let Some(v) = app.vivarium.as_mut() {
                    v.wallpaper.select(id);
                    v.refresh_wallpaper();
                }
            });
        }

        #[unsafe(method(toggleCage:))]
        fn toggle_cage(&self, _sender: &AnyObject) {
            APP.with(|cell| {
                let mut state = cell.borrow_mut();
                let Some(app) = state.as_mut() else { return };
                end_vivi_interact(app, true);
                cancel_transfer(app);
                if let Some(v) = app.vivarium.as_mut() {
                    v.cfg.enabled = !v.cfg.enabled;
                    unsafe {
                        if v.cfg.enabled { v.panel.orderFront(None); }
                        else { v.panel.orderOut(None); }
                    }
                    v.dirty = true;
                }
            });
        }

        #[unsafe(method(putInVivarium:))]
        fn put_in_vivarium(&self, _sender: &AnyObject) {
            APP.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(app) = b.as_mut() else { return };
                put_in_cage(app, None);
            });
        }

        #[unsafe(method(letOutVivarium:))]
        fn let_out_vivarium(&self, _sender: &AnyObject) {
            let mt = self.mtm();
            APP.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(app) = b.as_mut() else { return };
                let si = macos_wm::screen_info(mt).unwrap_or(ScreenInfo {
                    width: 1280.0, height: 800.0, dock_height: 0.0, menu_bar_height: 24.0,
                });
                let_all_out(app, &si);
            });
        }

        #[unsafe(method(enterMenuPet:))]
        fn enter_menu_pet(&self, sender: &NSMenuItem) {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    pet_menu::move_one(app, sender.tag() as usize, false, self.mtm());
                }
            });
        }

        #[unsafe(method(releaseMenuPet:))]
        fn release_menu_pet(&self, sender: &NSMenuItem) {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    pet_menu::move_one(app, sender.tag() as usize, true, self.mtm());
                }
            });
        }

        #[unsafe(method(removeMenuPet:))]
        fn remove_menu_pet(&self, sender: &NSMenuItem) {
            pet_menu::remove(sender.tag() as usize, self.mtm());
        }

        /// Called by debug context-menu items; `sender.tag()` indexes into
        /// `AppState::debug_menu_targets` to find the target state.
        #[unsafe(method(debugTriggerSelect:))]
        fn debug_trigger_select(&self, sender: &NSMenuItem) {
            APP.with(|cell| {
                let mut b = cell.borrow_mut();
                let Some(app) = b.as_mut() else { return };
                let tag: isize = unsafe { msg_send![sender, tag] };
                let idx = tag as usize;
                let id = app.debug_menu_char;
                if let Some(target) = app.debug_menu_targets.get(idx) {
                    if let Some(ch) = app.chars.iter_mut().find(|ch| ch.menu_id == id) {
                        ch.debug_trigger =
                            Some((target.clone(), crate::debug_menu::COUNTDOWN_SECS));
                    }
                }
            });
        }
    }
);

impl MenuDelegate {
    fn new(mt: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mt);
        // SAFETY: NSObject's `init` signature is correct.
        unsafe { msg_send![this, init] }
    }
}

// ---- Hover alpha ----

fn update_hover_alpha(panel: &NSPanel, config: &crate::config::Config, dragging: bool) {
    // While dragging, keep the panel at full opacity.
    if dragging {
        unsafe { panel.setAlphaValue(1.0) };
        return;
    }
    let mouse = unsafe { NSEvent::mouseLocation() };
    let frame = unsafe { panel.frame() };
    let over = unsafe { panel.isVisible() }
        && mouse.x >= frame.origin.x
        && mouse.x < frame.origin.x + frame.size.width
        && mouse.y >= frame.origin.y
        && mouse.y < frame.origin.y + frame.size.height;
    let target = if over { config.display.hover_alpha } else { 1.0 };
    let cur = unsafe { panel.alphaValue() };
    if (cur - target).abs() > 0.01 {
        unsafe { panel.setAlphaValue(target) };
    }
}

// ---- ⌘+drag event monitors ----

/// Register global + local monitors for ⌘-drag and hit-testing.
/// Returns the monitor handles that must be kept alive.
fn setup_drag_monitors() -> Vec<Retained<AnyObject>> {
    let mut monitors = Vec::new();
    let delete = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        if unsafe { event.as_ref().keyCode() } == 53
            && APP.with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .and_then(|mut a| {
                        a.as_mut().map(|app| {
                            if app.vivarium.as_ref().is_some_and(|v| v.interact.is_some()) {
                                end_vivi_interact(app, true);
                                true
                            } else {
                                cancel_transfer(app)
                            }
                        })
                    })
                    .unwrap_or(false)
            })
        {
            return std::ptr::null_mut();
        }
        if matches!(unsafe { event.as_ref().keyCode() }, 51 | 117)
            && APP.with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .is_some_and(|mut a| a.as_mut().is_some_and(editor::delete_focused))
            })
        {
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &*delete)
    } {
        monitors.push(m);
    }

    // Global monitors still run when the panel is click-through (⌘ not yet
    // applied, or the pointer raced ahead of FlagsChanged). Once a panel
    // accepts events, only local monitors see the same buttons.
    let mask_down = NSEventMask::LeftMouseDown;
    let blk_down = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| {
        let ev = unsafe { ev.as_ref() };
        let flags = unsafe { ev.modifierFlags() };
        if !flags.contains(NSEventModifierFlags::Command) {
            return;
        }
        let mouse_ns = unsafe { NSEvent::mouseLocation() };
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            let Some(app) = b.as_mut() else { return };
            handle_cmd_left_down(app, mouse_ns);
        });
    });
    if let Some(m) = unsafe {
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask_down, &*blk_down)
    } {
        monitors.push(m);
    }

    let mask_drag = NSEventMask::LeftMouseDragged;
    let blk_drag = block2::RcBlock::new(move |_ev: std::ptr::NonNull<NSEvent>| {
        APP.with(|cell| {
            let Ok(mut b) = cell.try_borrow_mut() else { return };
            let Some(app) = b.as_mut() else { return };
            let mouse_ns = unsafe { NSEvent::mouseLocation() };
            handle_left_dragged(app, mouse_ns);
        });
    });
    if let Some(m) = unsafe {
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask_drag, &*blk_drag)
    } {
        monitors.push(m);
    }

    let mask_up = NSEventMask::LeftMouseUp;
    let blk_up = block2::RcBlock::new(move |_ev: std::ptr::NonNull<NSEvent>| {
        APP.with(|cell| {
            let Ok(mut b) = cell.try_borrow_mut() else { return };
            let Some(app) = b.as_mut() else { return };
            handle_left_up(app);
        });
    });
    if let Some(m) = unsafe {
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask_up, &*blk_up)
    } {
        monitors.push(m);
    }

    let blk_local_down = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let click=unsafe{ev.as_ref().windowNumber()};
        if APP.with(|cell|cell.try_borrow_mut().ok().and_then(|mut b|{
            let app=b.as_mut()?;
            if click!=app.vivarium.as_ref()?.panel.windowNumber(){return Some(false)}
            let event=unsafe{ev.as_ref()};
            let frame=app.vivarium.as_ref()?.panel.frame();
            let local=event.locationInWindow();
            Some(editor::down(app,NSPoint::new(frame.origin.x+local.x,frame.origin.y+local.y)))
        }).unwrap_or(false)){return ev.as_ptr()}
        let flags = unsafe { ev.as_ref().modifierFlags() };
        if !flags.contains(NSEventModifierFlags::Command) {
            return ev.as_ptr();
        }
        let mouse_ns = unsafe { NSEvent::mouseLocation() };
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            if let Some(app) = b.as_mut() {
                handle_cmd_left_down(app, mouse_ns);
            }
        });
        // Do not consume mouse-down: the panel must become the tracking window
        // so subsequent dragged / up events stay in-app. Finder never sees this
        // click because ignoresMouseEvents is already false.
        ev.as_ptr()
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_down, &*blk_local_down)
    } {
        monitors.push(m);
    }

    let blk_local_drag = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let event=unsafe{ev.as_ref()};
        let local=event.locationInWindow();
        let mouse_ns=event.window(MainThreadMarker::new().unwrap()).map_or_else(
            || unsafe{NSEvent::mouseLocation()},|w|w.convertPointToScreen(local));
        let handled = APP.with(|cell| {
            let Ok(mut b) = cell.try_borrow_mut() else { return false };
            b.as_mut().is_some_and(|app| handle_left_dragged(app, mouse_ns))
        });
        if handled { std::ptr::null_mut() } else { ev.as_ptr() }
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_drag, &*blk_local_drag)
    } {
        monitors.push(m);
    }

    let blk_local_up = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let handled = APP.with(|cell| {
            let Ok(mut b) = cell.try_borrow_mut() else { return false };
            b.as_mut().is_some_and(|app| handle_left_up(app))
        });
        if handled { std::ptr::null_mut() } else { ev.as_ptr() }
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_up, &*blk_local_up)
    } {
        monitors.push(m);
    }

    // Command opens the pet or glass menu. Option+Command opens the debugger.
    //
    // Using a LOCAL monitor (not global) is essential: local monitors can return nil to
    // consume the event, preventing it from reaching the underlying app (Finder/Desktop).
    // update_cmd_hit_participation sets ignoresMouseEvents=false while ⌘ is held over
    // a panel, so Option+Command right-clicks are delivered here rather than to Finder.
    let mask_rdown = NSEventMask::RightMouseDown;
    let blk_rdown = block2::RcBlock::new(move |_ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let flags = unsafe { _ev.as_ref().modifierFlags() };
        if flags.contains(NSEventModifierFlags::Command) && !flags.contains(NSEventModifierFlags::Option) {
            let event = unsafe { _ev.as_ref() };
            let menu = APP.with(|cell| {
                let mut state = cell.try_borrow_mut().ok()?;
                let app = state.as_mut()?;
                update_cmd_hit_participation(app);
                pet_menu::context(app, event.windowNumber())
            });
            if let Some((menu, view)) = menu {
                unsafe { NSMenu::popUpContextMenu_withEvent_forView(&menu, event, &view); }
                return std::ptr::null_mut();
            }
        }
        if !flags.contains(NSEventModifierFlags::Option)
            || !flags.contains(NSEventModifierFlags::Command)
        {
            return _ev.as_ptr(); // not our gesture — pass through unchanged
        }
        let mouse_ns = unsafe { NSEvent::mouseLocation() };

        // Gather menu info and store targets — all within a single borrow.
        struct MenuInfo {
            header: String,
            outing_str: String,
            target_labels: Vec<String>,
        }
        let result = APP.with(|cell| -> Option<MenuInfo> {
            let mut b = cell.borrow_mut();
            let app = b.as_mut()?;

            let window = unsafe { _ev.as_ref().windowNumber() };
            let ch = app.chars.iter().find(|ch| {
                ch.panel.windowNumber() == window && pet_pixel_at(ch, mouse_ns)
            })?;
            let cfg = ch.config.lock().unwrap().current.clone();

            let surface_str = crate::debug_menu::surface_name(&ch.surface);
            let state_str   = crate::debug_menu::state_name(&ch.anim_state);
            let dur_str = crate::debug_menu::state_elapsed_duration(&ch.anim_state)
                .map(|(e, d)| format!(" ({:.0}s / {:.0}s)", d - e, d))
                .unwrap_or_default();
            let header = format!("{} — {}{}", surface_str, state_str, dur_str);
            let outing_str = ch.behavior.outing_info(&cfg)
                .map(|(r, t)| if app.lang == "ja" {
                    format!("次の外出: {:.0}秒 / {:.0}秒", r, t)
                } else {
                    format!("Next outing: {:.0}s / {:.0}s", r, t)
                })
                .unwrap_or_default();

            let targets = crate::debug_menu::trigger_targets(
                &ch.surface, &ch.anim_state, ch.facing, &cfg,
            );
            if targets.is_empty() {
                return None;
            }

            let labels: Vec<String> = targets.iter().map(|t| t.label.clone()).collect();
            // Store target states for dispatching via debugTriggerSelect:.
            app.debug_menu_char = ch.menu_id;
            app.debug_menu_targets = targets.into_iter().map(|t| t.state).collect();

            Some(MenuInfo { header, outing_str, target_labels: labels })
        });

        let Some(info) = result else {
            return _ev.as_ptr(); // no matching panel — pass through
        };

        // Get a raw pointer to MenuDelegate (safe: AppState keeps it alive).
        let handler_ptr: *const MenuDelegate = APP.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|app| &*app._menu_handler as *const MenuDelegate)
                .unwrap_or(std::ptr::null())
        });
        if handler_ptr.is_null() { return _ev.as_ptr(); }

        let mt = unsafe { MainThreadMarker::new_unchecked() };
        unsafe {
            let menu = NSMenu::init(NSMenu::alloc(mt));
            let (): () = msg_send![&*menu, setAutoenablesItems: false];

            // Info header (disabled — display only).
            let info_item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mt),
                &NSString::from_str(&info.header),
                None,
                &NSString::from_str(""),
            );
            let (): () = msg_send![&*info_item, setEnabled: false];
            menu.addItem(&info_item);

            if !info.outing_str.is_empty() {
                let outing_item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mt),
                    &NSString::from_str(&info.outing_str),
                    None,
                    &NSString::from_str(""),
                );
                let (): () = msg_send![&*outing_item, setEnabled: false];
                menu.addItem(&outing_item);
            }

            menu.addItem(&NSMenuItem::separatorItem(mt));

            let handler = &*handler_ptr;
            for (i, label) in info.target_labels.iter().enumerate() {
                let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mt),
                    &NSString::from_str(label),
                    Some(objc2::sel!(debugTriggerSelect:)),
                    &NSString::from_str(""),
                );
                let (): () = msg_send![&*item, setTag: i as isize];
                let (): () = msg_send![&*item, setTarget: handler];
                menu.addItem(&item);
            }

            // Show at NS screen coordinates (nil inView → screen coords).
            let (): () = msg_send![
                &*menu,
                popUpMenuPositioningItem: std::ptr::null::<NSMenuItem>(),
                atLocation: mouse_ns,
                inView: std::ptr::null::<objc2_app_kit::NSView>()
            ];
        }

        // Return nil to consume the event — Finder never sees this right-click.
        std::ptr::null_mut()
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_rdown, &*blk_rdown)
    } {
        monitors.push(m);
    }

    // FlagsChanged / MouseMoved — flip ignoresMouseEvents as soon as ⌘ is held
    // over a mate or the cage, so the subsequent mouse-down never reaches Finder.
    let mask_flags = NSEventMask::FlagsChanged;
    let blk_flags = block2::RcBlock::new(move |_ev: std::ptr::NonNull<NSEvent>| {
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            let Some(app) = b.as_mut() else { return };
            update_cmd_hit_participation(app);
        });
    });
    if let Some(m) = unsafe {
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask_flags, &*blk_flags)
    } {
        monitors.push(m);
    }
    let blk_local_flags = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            if let Some(app) = b.as_mut() {
                update_cmd_hit_participation(app);
            }
        });
        ev.as_ptr()
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_flags, &*blk_local_flags)
    } {
        monitors.push(m);
    }

    let mask_move = NSEventMask::MouseMoved;
    let blk_move = block2::RcBlock::new(move |_ev: std::ptr::NonNull<NSEvent>| {
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            let Some(app) = b.as_mut() else { return };
            update_cmd_hit_participation(app);
        });
    });
    if let Some(m) = unsafe {
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask_move, &*blk_move)
    } {
        monitors.push(m);
    }
    let blk_local_move = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        APP.with(|cell| {
            let mut b = cell.borrow_mut();
            if let Some(app) = b.as_mut() {
                update_cmd_hit_participation(app);
            }
        });
        ev.as_ptr()
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask_move, &*blk_local_move)
    } {
        monitors.push(m);
    }

    monitors
}



/// Convert the character's current `surface` and local position into the
/// NS frameOrigin (bottom-left corner of the panel in NS coords).
///
/// `char_pos` is the CG position of the character (used only for `Airborne`).
/// `sprite_sz` is the panel / image size in NS points.
/// `anchor` is the attachment offset in scaled display pixels.
fn surface_to_ns_origin(
    surface: &Surface,
    char_pos: (f64, f64),
    sprite_sz: (f64, f64),
    anchor: Anchor,
    stand_anchor_y: f64,
    wins: &[WinInfo],
    si: &ScreenInfo,
) -> NSPoint {
    let (sw, sh) = sprite_sz;
    let cg_to_ns_y = |cg_y: f64, height: f64| si.height - cg_y - height;

    match surface {
        // Free-flight: char_pos is the CG top-left corner of the sprite.
        Surface::Airborne => {
            let (cx, cy) = char_pos;
            NSPoint::new(cx, cg_to_ns_y(cy, sh))
        }

        // Floor: foot at floor_y (CG), centred horizontally on x.
        // Shift up by stand_anchor_y so the bottom of the sprite sits at the
        // visible floor instead of being hidden behind the Dock.
        Surface::Desktop { x } => {
            let ns_foot = si.height - si.floor_y();
            NSPoint::new(x - sw / 2.0, ns_foot - anchor.y + stand_anchor_y)
        }

        // Window top: foot on the window's top edge, x_local from left edge.
        Surface::WindowTop { win_id, x_local } => {
            let Some(win) = macos_wm::find_win(*win_id, wins) else {
                return NSPoint::ZERO;
            };
            let ns_top = si.height - win.y;
            NSPoint::new(win.x + x_local - sw / 2.0, ns_top - anchor.y)
        }

        // Wall: grip line at y_local below window top.
        // anchor.x = distance from **right** edge to grip line (for right wall).
        // Mirrored sprite (left wall): grip is the same distance from the left edge.
        Surface::WindowWall { win_id, side, y_local } => {
            let Some(win) = macos_wm::find_win(*win_id, wins) else {
                return NSPoint::ZERO;
            };
            // Vertical: centre sprite on grip row.
            let ns_grip = si.height - (win.y + y_local);
            let ns_y = ns_grip - sh / 2.0;
            let ns_x = match side {
                Side::Right => win.right() - sw + anchor.x,
                Side::Left  => win.x - anchor.x,
            };
            NSPoint::new(ns_x, ns_y)
        }

        // Upper corner: foot on window top, grip against the wall.
        // Two cases based on anchor type:
        //   point attachment (s-hang-corner, f-hang-corner): anchor.x > 0
        //     Side::Right: sprite_left + anchor.x = win.right() → ns_x = win.right() - anchor.x
        //     Side::Left (mirrored): ns_x = win.x - sw + anchor.x
        //   line_y attachment (f-sit, f-lie, f-stand): anchor.x == 0
        //     Sprite is a front-facing symmetric sprite resting on the corner.
        //     Align sprite edge to window corner edge.
        //     Side::Right: ns_x = win.right() - sw
        //     Side::Left:  ns_x = win.x
        Surface::WindowUpperCorner { win_id, side } => {
            let Some(win) = macos_wm::find_win(*win_id, wins) else {
                return NSPoint::ZERO;
            };
            let ns_top = si.height - win.y;
            let ns_y = ns_top - anchor.y;
            let ns_x = if anchor.x > 0.0 {
                // point attachment (hang-corner sprites)
                match side {
                    Side::Right => win.right() - anchor.x,
                    Side::Left  => win.x - sw + anchor.x,
                }
            } else {
                // line_y attachment (f-sit, f-lie, …): align to corner edge
                match side {
                    Side::Right => win.right() - sw,
                    Side::Left  => win.x,
                }
            };
            NSPoint::new(ns_x, ns_y)
        }

        // Window bottom: foot on the window's bottom edge, x_local from left edge.
        Surface::WindowBottom { win_id, x_local } => {
            let Some(win) = macos_wm::find_win(*win_id, wins) else {
                return NSPoint::ZERO;
            };
            let ns_foot = si.height - win.bottom();
            NSPoint::new(win.x + x_local - sw / 2.0, ns_foot - anchor.y)
        }

        // Window interior: centre sprite on (x_local, y_local) in window-local coords.
        Surface::WindowInterior { win_id, x_local, y_local } => {
            let Some(win) = macos_wm::find_win(*win_id, wins) else {
                return NSPoint::ZERO;
            };
            let cg_x = win.x + x_local;
            let cg_y = win.y + y_local;
            NSPoint::new(cg_x - sw / 2.0, cg_to_ns_y(cg_y, sh) - sh / 2.0 + anchor.y)
        }

    }
}

fn tick_char(
    ch: &mut CharState,
    cfg: &Config,
    si: &ScreenInfo,
    wins: &[WinInfo],
    _mt: MainThreadMarker,
    sprite_size: f64,
) {
    // While dragging, skip physics and state machine — panel position is
    // updated directly by the drag event monitor.
    if ch.drag_offset.is_some() {
        ch.gesture.cancel();
        ch.gait.reset();
        ch.wall_motion.reset();
        update_hover_alpha(&ch.panel, cfg, true);
        return;
    }

    // Compute dt, capped to avoid large jumps after pauses.
    let now = Instant::now();
    let dt = now.duration_since(ch.last_tick).as_secs_f64().min(0.1);
    ch.last_tick = now;

    // Surface validity check.
    if !macos_wm::surface_still_valid(&ch.surface, wins) {
        let fallback = {
            let ctx = BehaviorContext {
                state: &ch.anim_state,
                surface: &ch.surface,
                elapsed_secs: 0.0,
                config: cfg,
                rng01: 0.0,
                surface_progress: 0.5,
                facing: ch.facing,
                at_edge: false,
                surface_edge_info: SurfaceEdge::None,
                jump_target: None,
                attract_target: None,
            };
            ch.behavior.on_surface_lost(&ctx)
        };

        // Reposition char_pos so the falling sprite appears centered on the
        // same screen point as the sprite that was just visible.
        // last_screen_pos is the CG top-left of the last rendered sprite;
        // compute its center, then derive the new top-left for the falling
        // sprite so it shares that center.
        {
            let sr_cur = sprite_for_state(&ch.anim_state, ch.facing, &ch.assets.animations);
            let sr_new = sprite_for_state(&fallback, ch.facing, &ch.assets.animations);
            if let (Some(cur_sz), Some(new_sz)) = (
                ch.assets.dimensions(&sr_cur.name),
                ch.assets.dimensions(&sr_new.name),
            ) {
                let center_cx = ch.last_screen_pos.0 + cur_sz.width / 2.0
                    + sr_cur.foot_offset(&ch.assets.feet, ch.assets.cage.native_size(&sr_cur.name).0, cur_sz.width);
                let center_cy = ch.last_screen_pos.1 + cur_sz.height / 2.0;
                ch.char_pos = (
                    center_cx - new_sz.width  / 2.0,
                    center_cy - new_sz.height / 2.0,
                );
            }
        }

        ch.anim_state = fallback;
        ch.surface = Surface::Airborne;
    }

    // Advance per-state animation timers / frame counters.
    let elapsed = advance_anim(&mut ch.anim_state, dt, cfg, &ch.assets.animations);

    if let Some(ref mut aq) = ch.aquatic {
        // --- Water physics ---
        let wa = ch.assets.surfaces.water_affinity;
        if let Surface::WindowInterior { win_id, ref mut x_local, ref mut y_local } = ch.surface {
            if let Some(&win) = macos_wm::find_win(win_id, wins) {
                let mut rng = rand::rngs::SmallRng::seed_from_u64(
                    now.elapsed().subsec_nanos() as u64 ^ (win_id as u64).wrapping_mul(6364136223846793005),
                );
                physics::tick_water(
                    x_local,
                    y_local,
                    aq,
                    physics::WaterBounds { x: 0.0, y: 0.0, w: win.w, h: win.h },
                    &cfg.water,
                    wa,
                    sprite_size / 2.0,
                    dt,
                    &mut rng,
                );

                // Rest/wake transitions (resting only triggers near the bottom).
                let was_resting = aq.resting;
                if aq.resting {
                    let wake_p = (cfg.water.wake_prob_per_sec * dt).clamp(0.0, 1.0);
                    if rng.random_bool(wake_p) { aq.resting = false; }
                } else if *y_local > win.h - cfg.water.thigmotaxis_margin {
                    let rest_p = (cfg.water.rest_prob_per_sec * dt).clamp(0.0, 1.0);
                    if rng.random_bool(rest_p) { aq.resting = true; }
                }
                // Flip animation state when rest/swim mode changes.
                if was_resting != aq.resting {
                    if aq.resting {
                        ch.anim_state = State::LieIdle {
                            head_front: false, elapsed: 0.0,
                            duration: f64::MAX, head_timer: 0.0,
                        };
                    } else {
                        ch.anim_state = State::Walking { dir: ch.facing, frame: 0, frame_elapsed: 0.0 };
                    }
                }

                // Exit water: only when swimming and near a top corner.
                if let Surface::WindowInterior { win_id: eid, x_local: xl, y_local: yl } = ch.surface {
                    if !aq.resting && yl < cfg.water.thigmotaxis_margin * 0.5 {
                        let exit_prob = (cfg.water.exit_prob_per_sec * (1.0 - wa) * dt).clamp(0.0, 1.0);
                        let side = if xl < win.w / 2.0 { Side::Left } else { Side::Right };
                        let corner_x = match side { Side::Left => 0.0, Side::Right => win.w };
                        if (xl - corner_x).abs() < sprite_size && rng.random_bool(exit_prob) {
                            ch.surface = Surface::WindowUpperCorner { win_id: eid, side };
                            ch.aquatic = None;
                            ch.anim_state = State::CornerTransitionFront {
                                elapsed: 0.0, going_up: true, side,
                            };
                        }
                    }
                }
            }
        }
        // Update facing and Walking dir to match swim velocity (swimming only).
        if let Some(ref aq2) = ch.aquatic {
            if !aq2.resting {
                let new_dir = if aq2.vx < -1.0 { Some(Dir::Left) }
                              else if aq2.vx > 1.0 { Some(Dir::Right) }
                              else { None };
                if let Some(d) = new_dir {
                    ch.facing = d;
                    if let State::Walking { ref mut dir, .. } = ch.anim_state { *dir = d; }
                }
            }
        }
    } else {
        // Water entry into foreign windows is disabled (cage water is a later slice).
    }

    // Save CG y before position update for swept landing detection.
    let prev_cy = ch.char_pos.1;

    let psi = si.physics_screen();

    // Sprite sizes needed by physics functions.
    let stand_size = ch.assets.size("s-stand");
    let jump_size  = ch.assets.size("s-jump");
    let hang_h     = ch.assets.size("s-hang-wall-0").1;

    let stand_size = if ch.assets.feet.contains_key("s-stand") {
        (sprite_size, stand_size.1)
    } else { stand_size };
    ch.gait.dragon = ch.species == "bearded_dragon" && ch.assets.dragon_motion;
    ch.gait.turtle = ch.species == "pond_turtle" && ch.assets.turtle_motion;
    let (travel_dt, start) = ch.gait.desktop_step(
        &ch.anim_state, &ch.surface, &ch.assets.animations, ch.species, dt,
    );
    let travel_dt = if ch.gait.dragon || ch.gait.turtle {
        ch.wall_motion.travel_dt(&ch.anim_state, &ch.surface, wins, sprite_size, ch.gait.dragon, travel_dt)
    } else {
        travel_dt
    };
    physics::integrate_velocity(&ch.anim_state, &mut ch.surface, &mut ch.char_pos, cfg, &psi, sprite_size, travel_dt, wins);
    ch.gait.desktop_pose(&mut ch.anim_state, &ch.surface, start, sprite_size, &ch.assets.animations);
    physics::apply_gravity(&mut ch.anim_state, cfg.jump.gravity, dt);
    physics::check_airborne_arrival(&mut ch.anim_state, &mut ch.surface, &mut ch.char_pos, &mut ch.facing, wins, hang_h, stand_size.0, jump_size.1);
    physics::check_off_screen(&mut ch.anim_state, &mut ch.surface, &mut ch.char_pos, &psi, stand_size, si.menu_bar_height);

    // Landing detection (swept check).
    if let Some(li) = physics::check_landing(&ch.anim_state, prev_cy, ch.char_pos, &psi, wins, sprite_size, jump_size) {
        let new_anim = {
            let ctx = BehaviorContext {
                state: &ch.anim_state,
                surface: &li.new_surface,
                elapsed_secs: 0.0,
                config: cfg,
                rng01: 0.0,
                surface_progress: 0.5,
                facing: ch.facing,
                at_edge: false,
                surface_edge_info: SurfaceEdge::None,
                jump_target: None,
                attract_target: None,
            };
            ch.behavior.on_landed(&ctx)
        };
        let stand_anchor = ch.assets.anchor("s-stand").unwrap_or(Anchor { x: 0.0, y: 0.0 });
        ch.char_pos    = (li.foot_x - jump_size.0 / 2.0, li.surface_y - stand_size.1 + stand_anchor.y);
        ch.surface     = li.new_surface;
        ch.anim_state = if std::mem::take(&mut ch.pending_drop) {
            ch.behavior_engine.state_after_drop(new_anim)
        } else {
            new_anim
        };
    }

    // Compute surface_progress, at_edge, jump_target.
    let sr_for_ctx = match &ch.anim_state {
        State::TurningAround { elapsed, .. } => {
            let progress = (*elapsed / cfg.floor.turn_duration).clamp(0.0, 1.0);
            sprite_for_turn(progress, ch.facing)
        }
        other => sprite_for_state(other, ch.facing, &ch.assets.animations),
    };
    let sprite_sz = ch.assets.size(&sr_for_ctx.name);
    // A long tail may overhang the support. Keep the full image for drawing.
    let sprite_sz = if ch.assets.feet.contains_key(&sr_for_ctx.name) {
        (sprite_size, sprite_sz.1)
    } else { sprite_sz };
    ch.last_sprite_w = sprite_sz.0;
    let (surface_progress, at_edge, jump_target, attract_target) = physics::surface_context(
        &ch.surface, sprite_sz.0, ch.facing,
        cfg.jump.wall_jump_max_dist, cfg.jump.wall_jump_floor_margin,
        cfg.jump.climb_attract_dist, cfg.corner.corner_jump_dist, wins, &psi,
    );

    // Save to_dir if a TurningAround completes this tick.
    let turn_to_dir = if let State::TurningAround { to_dir, .. } = &ch.anim_state {
        Some(*to_dir)
    } else {
        None
    };

    // Run behavior state machine.
    let transition = {
        let ctx = BehaviorContext {
            state: &ch.anim_state,
            surface: &ch.surface,
            elapsed_secs: elapsed,
            config: cfg,
            rng01: 0.0,
            surface_progress,
            facing: ch.facing,
            at_edge,
            surface_edge_info: SurfaceEdge::compute(&ch.surface, at_edge, surface_progress),
            jump_target,
            attract_target,
        };
        ch.behavior.next_state(&ctx)
    };
    match transition {
        Transition::Stay => {}
        Transition::To(new_state) => {
            let mut new_state = new_state;
            if let Some(dir) = turn_to_dir { ch.facing = dir; }
            let sz = physics::TerrestrialSizes {
                hang_h,
                stand_w:  stand_size.0,
                walk_w:   if ch.assets.feet.contains_key("s-walk-0") { sprite_size } else { ch.assets.size("s-walk-0").0 },
                jump_w:   jump_size.0,
                jump_h:   jump_size.1,
                sprite_w: sprite_sz.0,
            };
            physics::resolve_transition(
                &mut new_state, &ch.anim_state, &mut ch.surface,
                &mut ch.char_pos, &mut ch.facing, cfg, wins, &sz,
                ch.assets.surfaces.water_affinity, ch.last_screen_pos,
            );
            ch.anim_state = new_state;
        }
    }

    // Debug trigger: forced state override after countdown.
    let fired = ch.debug_trigger.as_mut()
        .map(|(_, r)| { *r -= dt; *r <= 0.0 })
        .unwrap_or(false);
    if fired {
        if let Some((target, _)) = ch.debug_trigger.take() {
            ch.anim_state = target;
        }
    }

    // Keep facing in sync with Walking/Running direction (land only; water updates facing via vx).
    if ch.aquatic.is_none() {
        if let State::Walking { dir, .. } | State::Running { dir, .. } = &ch.anim_state {
            ch.facing = *dir;
        }
    }

    // Select sprite and update panel position.
    let ready = ch.assets.gestures && ch.bubble_state.is_none()
        && crate::gesture::desktop_ready(&ch.anim_state, &ch.surface, at_edge);
    ch.gesture.prepare_desktop(ch.gait.dragon, &ch.anim_state);
    ch.gesture.advance(ch.species, crate::gesture::Scene::Desktop, ch.facing, dt,
        ready, ch.behavior_engine.personality().curiosity);
    let wall = if ch.gait.turtle || ch.gait.dragon {
        ch.wall_motion.sample_for(&ch.anim_state, &ch.surface, wins, sprite_size, cfg, ch.gait.dragon)
    } else { None };
    let wall_shift = wall.as_ref().map_or(0., |(_, dy)| *dy);
    let sr = wall.map(|(sprite, _)| sprite)
        .or_else(|| ch.gesture.sprite(crate::gesture::Scene::Desktop, ch.facing)).unwrap_or_else(|| match &ch.anim_state {
        State::Walking { dir, .. } => ch.gait.posture(*dir).unwrap_or_else(|| {
            sprite_for_state(&ch.anim_state, ch.facing, &ch.assets.animations)
        }),
        State::TurningAround { elapsed, .. } => {
            let progress = (*elapsed / cfg.floor.turn_duration).clamp(0.0, 1.0);
            sprite_for_turn(progress, ch.facing)
        }
        other => ch.gait.desktop_stop(other, &ch.surface, ch.facing)
            .unwrap_or_else(|| sprite_for_state(other, ch.facing, &ch.assets.animations)),
    });
    // ---- Rendering: skip Cocoa calls that are identical to last tick ----

    let anchor = ch.assets.anchor(&sr.name).unwrap_or(Anchor { x: 0.0, y: 0.0 });
    let stand_anchor_y = ch.assets.anchor("s-stand").map(|a| a.y).unwrap_or(0.0);
    let sz = ch.assets.size(&sr.name);
    let stand_anchor_y = if ch.assets.feet.contains_key(&sr.name) { anchor.y } else { stand_anchor_y };
    let mut origin = surface_to_ns_origin(&ch.surface, ch.char_pos, sz, anchor, stand_anchor_y, wins, si);
    ch.support_offset = sr.foot_offset(&ch.assets.feet, ch.assets.cage.native_size(&sr.name).0, sz.0);
    origin.x -= ch.support_offset;
    origin.y -= wall_shift;
    let y_offset = vertical_offset(&ch.anim_state, &ch.assets.animations);
    let z_host   = surface_host_win_id(&ch.surface).or_else(|| {
        match &ch.anim_state {
            State::JumpRunup { target_win_id, .. } |
            State::Airborne  { target_win_id, .. } => Some(*target_win_id),
            _ => None,
        }
    });

    ch.show_pose(&sr.name, sr.mirror);
    let prev = ch.last_rendered.as_ref();
    // Position: only move when origin or vertical-offset changed.
    if prev.map_or(true, |p| p.origin != (origin.x, origin.y) || p.y_offset != y_offset) {
        ch.set_sprite_origin(origin.x, origin.y + y_offset);
    }

    // Record the rendered position so surface-lost and jump-launch code can
    // read back where the character actually was last tick.
    ch.last_screen_pos = (origin.x, si.height - origin.y - sz.1);

    // Z-order: mirror the Windows GW_HWNDPREV approach.
    //
    // Read the first foreign window above the host from the cached wins list
    // (front-to-back order). The list itself stays on the tiered refresh;
    // this is not a CGWindowList query.
    // When above_id is Some: insert panel just below it (between it and host).
    // When above_id is None: host is frontmost; panel goes directly above it.
    // On Desktop (z_host == None): panel comes to front, and only when the
    // host id changes.
    //
    // While hosted, reapply every tick. The panel is a NonactivatingPanel at
    // NSNormalWindowLevel, so the key window can move back in front of it
    // after a single orderWindow without changing the cached ids. Skipping
    // until those ids change leaves the character behind that window.
    let z_above_host_id: Option<u32> = z_host.and_then(|host_id| {
        let host_pos = wins.iter().position(|w| w.id == host_id)?;
        if host_pos == 0 { None } else { wins.get(host_pos - 1).map(|w| w.id) }
    });

    let on_window     = z_host.is_some();
    let host_changed  = prev.map_or(true, |p| p.z_host_id       != z_host);
    let above_changed = prev.map_or(true, |p| p.z_above_host_id != z_above_host_id);
    if on_window || host_changed || above_changed {
        unsafe {
            match (z_host, z_above_host_id) {
                (None, _) => {
                    ch.panel.orderFront(None);
                }
                (Some(host_id), None) => {
                    // Host is the frontmost foreign window; place panel just above it.
                    let (): () = msg_send![&*ch.panel, orderWindow: 1_isize relativeTo: host_id as isize];
                }
                (Some(_), Some(above_id)) => {
                    // Place panel just below the foreign window that sits above the host.
                    // NSWindowBelow = -1.
                    let (): () = msg_send![&*ch.panel, orderWindow: -1_isize relativeTo: above_id as isize];
                }
            }
        }
    }

    ch.last_rendered = Some(RenderedState {
        sprite_name:     sr.name.to_owned(),
        mirror:          sr.mirror,
        origin:          (origin.x, origin.y),
        y_offset,
        z_host_id:       z_host,
        z_above_host_id,
    });

    // Hover alpha.
    update_hover_alpha(&ch.panel, cfg, ch.light != DragLight::Off);
}

// ---- Debug countdown status item ----

/// Update the status-item icon to reflect an active debug countdown.
/// Shows numbered SF Symbols (3.circle.fill / 2 / 1) while counting down,
/// then restores the default lizard icon when done.
#[allow(deprecated)]
fn update_badge(img: &NSImage) -> Retained<NSImage> {
    unsafe {
        let out = NSImage::initWithSize(NSImage::alloc(), NSSize::new(21., 19.));
        out.lockFocus();
        let draw = |part: &NSImage, x, y, w, h| {
            part.drawInRect_fromRect_operation_fraction(
                NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)),
                NSRect::new(NSPoint::ZERO, part.size()),
                objc2_app_kit::NSCompositingOperation::SourceOver, 1.,
            );
        };
        draw(img, 0., 1., 16., 12.);
        if let Some(arrow) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("arrow.up.circle.fill"), None,
        ) { draw(&arrow, 12., 10., 9., 9.); }
        out.unlockFocus();
        out
    }
}

fn update_status_countdown(
    item: &objc2_app_kit::NSStatusItem,
    remaining: Option<f64>,
    mt: MainThreadMarker,
) {
    let sym = match remaining.map(|r| r.ceil() as u32) {
        Some(1)          => "1.circle.fill",
        Some(2)          => "2.circle.fill",
        Some(n) if n > 2 => "3.circle.fill",
        _                => "lizard.fill",
    };
    let badge = crate::update::enabled() && crate::update::available();
    thread_local! {
        static LAST: std::cell::Cell<Option<(&'static str, bool)>> = const { std::cell::Cell::new(None) };
    }
    if LAST.get() == Some((sym, badge)) { return; }
    unsafe {
        let Some(btn) = item.button(mt) else { return };
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(sym),
            None,
        ) {
            let icon = if badge { update_badge(&img) } else { img };
            icon.setTemplate(true);
            btn.setImage(Some(&icon));
            LAST.set(Some((sym, badge)));
        }
    }
}

/// Relaunch with a new PID after the settings window closes. Must run on the main thread so the
/// status item is removed before exit (`exec` reuses the PID and breaks the menu bar).
fn perform_settings_restart(mt: MainThreadMarker) {
    if let Ok(exe) = std::env::current_exe() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Err(e) = Command::new(&exe).args(&args).spawn() {
            eprintln!("[petitmates] settings restart spawn failed: {e}");
        }
    } else {
        eprintln!("[petitmates] settings restart: could not resolve current_exe");
    }

    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_ref() {
            unsafe {
                NSStatusBar::systemStatusBar().removeStatusItem(&app._status_item);
            }
        }
    });

    unsafe {
        NSApplication::sharedApplication(mt).terminate(None);
    }
}

fn update_ja() -> bool {
    APP.with_borrow(|s| s.as_ref().is_some_and(|a| a.lang == "ja"))
}

fn tick() {
    if crate::update::enabled() {
        crate::update::tick(update_ja(), || APP.with_borrow_mut(|s| {
            s.as_mut().is_none_or(|a| a.editor.is_some() || a.library.running() || a.sync.update_blocked())
        }));
    }
    let mt = unsafe { MainThreadMarker::new_unchecked() };
    if crate::user_config::take_restart_request() {
        perform_settings_restart(mt);
        return;
    }

    APP.with(|cell| {
        let mut b = cell.borrow_mut();
        let Some(app) = b.as_mut() else { return };

        live_runtime::apply(app);
        live_runtime::advance(app);
        let Some(dt) = app.frame_clock.advance(Instant::now(), app.tick_rate) else {
            return;
        };

        // Compute screen info once for all characters.
        let si = macos_wm::screen_info(mt).unwrap_or(ScreenInfo {
            width: 1280.0, height: 800.0, dock_height: 0.0, menu_bar_height: 24.0,
        });

        // Tiered window-list refresh.
        // Phase 1 — all mutations to win_cache happen here before we borrow wins.
        let full_refresh = app.win_cache.ticks_until_refresh == 0;
        if full_refresh {
            macos_wm::list_windows_into(&mut app.win_cache.wins, &si);
            let attract_dist = app.chars.first()
                .map(|ch| ch.config.lock().unwrap().current.jump.climb_attract_dist)
                .unwrap_or(600.0);
            app.win_cache.ticks_until_refresh =
                next_refresh_interval(
                    app.chars.iter().filter(|ch| ch.affiliation == Affiliation::Desktop)
                        .map(|ch| (&ch.anim_state, &ch.surface)),
                    &app.win_cache.wins,
                    attract_dist,
                    5,
                );
        } else {
            app.win_cache.ticks_until_refresh -= 1;
            // Per-tick host-window update: refresh the cached entry for each
            // character's host window so rendering tracks window movement within
            // the high-frequency interval.
            for i in 0..app.chars.len() {
                if app.chars[i].affiliation == Affiliation::Vivarium {
                    continue;
                }
                if let Some(host_id) = surface_host_win_id(&app.chars[i].surface) {
                    match macos_wm::host_win_info(host_id) {
                        Some(fresh) => {
                            if let Some(entry) = app.win_cache.wins.iter_mut().find(|w| w.id == host_id) {
                                *entry = fresh;
                            }
                        }
                        None => {
                            // Window gone — evict so surface_still_valid fires this tick.
                            app.win_cache.wins.retain(|w| w.id != host_id);
                        }
                    }
                }
            }
        }

        // Phase 2 — tick each character using the (now stable) win_cache.
        // wins borrows win_cache; chars is a separate field so split-borrow is safe.
        let wins: &[WinInfo] = &app.win_cache.wins;

        for ch in &mut app.chars {
            // Hot-reload checks (file stat) and effective-config recomputation
            // are throttled to the window-list refresh boundary rather than run
            // every tick. Between refreshes the cached `effective_config` is
            // reused (a cheap stack copy — `Config` holds no heap data).
            if full_refresh {
                let params_changed = ch.config.lock().unwrap().reload_if_changed();
                let pers_changed = ch.behavior_engine.reload_personality_if_changed(ch.species);
                if params_changed || pers_changed {
                    ch.effective_config =
                        compute_effective_config(&ch.config, &ch.behavior_engine);
                }
            }
            let cfg = ch.effective_config.clone();
            if ch.affiliation == Affiliation::Vivarium
                || app
                    .vivarium
                    .as_ref()
                    .and_then(|v| v.transfer)
                    .is_some_and(|t| t.moved && t.id == ch.resident_id())
            {
                continue;
            }
            tick_char(ch, &cfg, &si, wins, mt, ch.assets.width());
        }

        // Post-tick: separate resting characters that are too close on the same surface.
        // Two passes ensure a third character gets nudged correctly even if it started
        // at the exact same position as the other two.
        {
            let n = app.chars.len();
            for _ in 0..2 {
                for i in 0..n {
                    for j in (i + 1)..n {
                        let resting_i = matches!(&app.chars[i].anim_state,
                            State::SitIdle { .. } | State::LieIdle { .. } |
                            State::Sleeping { .. } | State::CornerRest { .. }
                        );
                        let resting_j = matches!(&app.chars[j].anim_state,
                            State::SitIdle { .. } | State::LieIdle { .. } |
                            State::Sleeping { .. } | State::CornerRest { .. }
                        );
                        if !resting_i || !resting_j { continue; }

                        // Extract (is_window_top, win_id, position) — copies only, no refs held.
                        let info_i: Option<(bool, u32, f64)> = match &app.chars[i].surface {
                            Surface::Desktop { x }               => Some((false, 0, *x)),
                            Surface::WindowTop { win_id, x_local } => Some((true, *win_id, *x_local)),
                            _ => None,
                        };
                        let info_j: Option<(bool, u32, f64)> = match &app.chars[j].surface {
                            Surface::Desktop { x }               => Some((false, 0, *x)),
                            Surface::WindowTop { win_id, x_local } => Some((true, *win_id, *x_local)),
                            _ => None,
                        };
                        let (is_win_i, id_i, pos_i) = match info_i { Some(v) => v, None => continue };
                        let (is_win_j, id_j, pos_j) = match info_j { Some(v) => v, None => continue };

                        if is_win_i != is_win_j || id_i != id_j { continue; }

                        let half_sprite = (app.chars[i].assets.width() + app.chars[j].assets.width()) * 0.25;
                        let dist = (pos_i - pos_j).abs();
                        if dist >= half_sprite { continue; }

                        // Nudge char j away from char i by the overlap amount.
                        let nudge = if pos_j >= pos_i { half_sprite - dist } else { -(half_sprite - dist) };
                        // `at_edge` in surface_context fires when pos <= edge_margin + sprite_w/2.
                        // Use the actual last rendered sprite width (not display_width) because
                        // sprites can be wider than display_width after scaling (e.g. turtle s-sit).
                        // edge_margin is 2.0; add 1.0 extra so we stay just outside the zone.
                        let edge_buf = app.chars[j].last_sprite_w / 2.0 + 3.0;
                        match &mut app.chars[j].surface {
                            Surface::Desktop { x } => {
                                let new_x = (*x + nudge).clamp(edge_buf, si.width - edge_buf);
                                *x = new_x;
                            }
                            Surface::WindowTop { win_id, x_local } => {
                                let win_w = macos_wm::find_win(*win_id, &wins)
                                    .map(|w| w.w)
                                    .unwrap_or(f64::MAX);
                                *x_local = (*x_local + nudge).clamp(edge_buf, win_w - edge_buf);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        // Speech trigger evaluation.
        if app.speech_cfg.enabled {
            let now = Instant::now();
            let speech_dt = now.duration_since(app.speech_tick).as_secs_f64().min(0.5);
            app.speech_tick = now;
            let lock = live_runtime::speech_lock(app.last_speech, now, app.speech_cfg.speech_lock_sec);
            let font_sz  = app.font_size;

            // Advance existing bubbles.
            for ch in &mut app.chars {
                if let Some(bs) = &mut ch.bubble_state {
                    bs.remaining_sec -= speech_dt;
                    if bs.remaining_sec <= 0.0 {
                        // Expire.
                        if let Some(p) = ch.bubble_panel.take() {
                            unsafe { p.orderOut(None) };
                        }
                        ch.bubble_state = None;
                    } else {
                        // Update alpha for fade-out.
                        if let Some(p) = &ch.bubble_panel {
                            unsafe { p.setAlphaValue(bs.alpha()) };
                        }
                    }
                }
            }

            // Check for new speech lines.
            let weather_info = app.weather.get();
            for i in 0..app.chars.len() {
                if app.chars[i].affiliation == Affiliation::Vivarium {
                    continue;
                }
                let state = app.chars[i].anim_state.clone();
                if let Some(line) = app.chars[i].speech_engine.tick(&state, lock, weather_info.as_ref()) {
                    app.last_speech = Some(now);

                    // Show bubble.
                    if let Some(bs) = crate::speech::BubbleState::new(&line, &app.lang) {
                        let char_frame = app.chars[i].speech_frame();
                        let existing   = app.chars[i].bubble_panel.as_ref();
                        let panel = show_bubble(existing, &bs.text, font_sz, char_frame, &si, mt);
                        app.chars[i].bubble_panel = Some(panel);
                        app.chars[i].bubble_state = Some(bs);
                    }
                    // Fire OneShot animation alongside speech if specified.
                    if let Some(anim_name) = line.oneshot {
                        let ch = &mut app.chars[i];
                        if ch.assets.animations.contains_key(&anim_name) {
                            let return_to = Box::new(ch.anim_state.clone());
                            ch.anim_state = crate::behavior::State::OneShot {
                                animation: anim_name,
                                frame: 0,
                                frame_elapsed: 0.0,
                                done: false,
                                return_to,
                            };
                        }
                    }
                    break;
                }
            }
        }

        // Behavior animation triggers.
        {
            let weather_info = app.weather.get();
            for i in 0..app.chars.len() {
                let has_bubble = app.chars[i].bubble_state.is_some();
                let state      = app.chars[i].anim_state.clone();
                if let Some(anim_name) = app.chars[i].behavior_engine.tick(
                    &state, has_bubble, weather_info.as_ref(),
                ) {
                    let return_to = Box::new(state);
                    app.chars[i].anim_state = crate::behavior::State::OneShot {
                        animation: anim_name,
                        frame: 0,
                        frame_elapsed: 0.0,
                        done: false,
                        return_to,
                    };
                }
            }
        }

        // Update status item icon to show countdown when a debug trigger is pending.
        let min_remaining: Option<f64> = app.chars.iter()
            .filter_map(|c| c.debug_trigger.as_ref().map(|(_, r)| *r))
            .reduce(f64::min);
        update_status_countdown(&app._status_item, min_remaining, mt);

        // Reposition active bubble panels to track their character.
        for ch in &app.chars {
            if ch.bubble_state.is_none() { continue; }
            if let Some(bp) = &ch.bubble_panel {
                let char_frame = ch.speech_frame();
                let est_h = 60.0 + BUBBLE_TAIL_H;
                let tail_at_bottom = char_frame.origin.y + char_frame.size.height
                    + est_h + BUBBLE_MARGIN < si.height;
                let cx = char_frame.origin.x + char_frame.size.width / 2.0;
                let bp_frame = unsafe { bp.frame() };
                let bubble_x = (cx - bp_frame.size.width / 2.0).max(0.0)
                    .min(si.width - bp_frame.size.width);
                let bubble_y = if tail_at_bottom {
                    char_frame.origin.y + char_frame.size.height + BUBBLE_MARGIN
                } else {
                    char_frame.origin.y - bp_frame.size.height - BUBBLE_MARGIN
                };
                unsafe {
                    bp.setFrameOrigin(NSPoint::new(bubble_x, bubble_y));
                    // Keep bubble above character panel.
                    let char_num: isize = msg_send![&*ch.panel, windowNumber];
                    bp.orderWindow_relativeTo(
                        objc2_app_kit::NSWindowOrderingMode::Above,
                        char_num,
                    );
                }
            }
        }

        // A release may be delivered to another app after a tracking session
        // is interrupted. Finish the captured gesture on the next normal tick.
        let captured = app.chars.iter().any(|ch| ch.drag_offset.is_some())
            || app
                .vivarium
                .as_ref()
                .is_some_and(|v| v.interact.is_some() || v.residents.captured().is_some());
        if captured
            && macos_wm::escape_pressed()
            && app
                .vivarium
                .as_ref()
                .is_some_and(|v| v.transfer.is_some() || v.interact.is_some())
        {
            end_vivi_interact(app, true);
            cancel_transfer(app);
        } else if captured && unsafe { NSEvent::pressedMouseButtons() } & 1 == 0 {
            handle_left_up(app);
        }
        // ⌘ over a mate / cage (or an in-progress ⌘-drag) makes that panel
        // accept events so Finder never sees the click. Without ⌘, click-through.
        update_cmd_hit_participation(app);

        if app.editor.is_none() {
            tick_vivarium_chars(app, dt);
        }
        present_vivarium(app);
    });
}


// ---- Entry point ----

pub fn run() {
    let mt = unsafe { MainThreadMarker::new_unchecked() };
    let app = NSApplication::sharedApplication(mt);
    unsafe { app.setActivationPolicy(NSApplicationActivationPolicy::Accessory) };

    // Create the status item as early as possible so that macOS (26+) registers
    // it with Control Center before the app's heavy initialization begins.
    // All menu action handlers guard against AppState not yet being initialized.
    let user_cfg = crate::user_config::load();
    let lang = crate::user_config::resolve_display_language(&user_cfg.display.language);
    let menu_handler = MenuDelegate::new(mt);
    let status_item = make_status_item(&menu_handler, mt, &lang, &user_cfg.weather);

    let bd_cdir = char_dir_for("bearded_dragon").expect("bearded_dragon asset directory not found");
    let pt_cdir = char_dir_for("pond_turtle").expect("pond_turtle asset directory not found");
    let lg_cdir = char_dir_for("leopard_gecko").expect("leopard_gecko asset directory not found");
    let bd_mf = manifest::load(&bd_cdir).expect("bearded_dragon manifest.toml missing or invalid");
    let pt_mf = manifest::load(&pt_cdir).expect("pond_turtle manifest.toml missing or invalid");
    let lg_mf = manifest::load(&lg_cdir).expect("leopard_gecko manifest.toml missing or invalid");
    let bd_config = make_shared(&bd_cdir);
    let pt_config = make_shared(&pt_cdir);
    let lg_config = make_shared(&lg_cdir);
    let sprite_size = user_cfg.display.sprite_size as f64;
    let bd_display_w = sprite_size;
    let pt_display_w = sprite_size;
    let lg_display_w = sprite_size;
    let bd_assets = Rc::new(SpriteAssets::load(&bd_cdir, &bd_mf, bd_display_w).expect("failed to load bearded_dragon sprites"));
    let pt_assets = Rc::new(SpriteAssets::load(&pt_cdir, &pt_mf, pt_display_w).expect("failed to load pond_turtle sprites"));
    let lg_assets = Rc::new(SpriteAssets::load(&lg_cdir, &lg_mf, lg_display_w).expect("failed to load leopard_gecko sprites"));

    let si = macos_wm::screen_info(mt)
        .unwrap_or(ScreenInfo { width: 1280.0, height: 800.0, dock_height: 0.0, menu_bar_height: 24.0 });

    let demo_mode = std::env::args().any(|a| a == "--demo");
    let initial_chars: Vec<CharState> = if demo_mode {
        // Demo mode: one bearded dragon with deterministic scripted behavior.
        let spawn = crate::user_config::Spawn {
            species: "bearded_dragon", profile_id: None, name: None, coat: None,
            individual: Default::default(),
        };
        vec![spawn_char(Rc::clone(&bd_assets), bd_config.clone(), &si, mt, true, spawn)]
    } else {
        user_cfg.keyed_startup_spawns().into_iter().map(|(key, spawn)| {
            let (assets, config) = match spawn.species {
                "pond_turtle" => (
                    assets_for_species("pond_turtle", &pt_assets, pt_display_w, spawn.coat),
                    pt_config.clone(),
                ),
                "leopard_gecko" => (Rc::clone(&lg_assets), lg_config.clone()),
                _ => (
                    assets_for_species("bearded_dragon", &bd_assets, bd_display_w, spawn.coat),
                    bd_config.clone(),
                ),
            };
            let mut ch = spawn_char(assets, config, &si, mt, false, spawn);
            ch.startup_key = Some(key);
            ch
        }).collect()
    };

    let weather_handle = crate::weather::spawn(&user_cfg.weather);

    let mut vivi_cfg = user_cfg.vivarium.clone();
    vivi_cfg.clamp();
    if let Some(screen) = NSScreen::mainScreen(mt) {
        vivi_cfg.backing_scale = screen.backingScaleFactor().max(1.0);
    }
    let vivi_layout = vivarium::library::Library::load_active(&mut vivi_cfg).unwrap_or_else(|e| {
        eprintln!("Cannot load saved cage: {e}");
        vivarium::LayoutLoader::load(vivi_cfg.habitat)
    });
    let vivarium = {
        let (panel, image_view) = make_vivarium_panel(mt, &vivi_cfg, &si);
        if vivi_cfg.enabled {
            unsafe { panel.orderFront(None) };
        }
        Some(VivariumWindow {
            wallpaper: vivarium::wallpaper::Mode::load(),
            temporary_normal: false,
            shell_hit: Default::default(),
            transfer: None,
            drag_start: NSPoint::new(0., 0.),
            residents: ResidentDrag::default(),
            resident_dirty: false,
            resident_pointer: None,
            panel,
            image_view,
            cfg: vivi_cfg,
            dirty: true,
            tiles: tiles::Tiles::default(),
            presented: None,
            cage_size: (0, 0),
            layer_back: None,
            layer_glass: None,
            layer_shelter: None,
            frame: None,
            layer_prop_front: None,
            layers_look: None,
            layers_layout: None,
            last_water_frame: 0,
            hover: Default::default(),
            last_blit: Vec::new(),
            backdrop_blur: None,
            cycle: Default::default(),
            interact: None,
            preview_size: None,
            light: DragLight::Off,
            drawn_light: DragLight::Off,
            drag_moved: false,
        })
    };

    // Register ⌘+drag event monitors.
    let event_monitors = setup_drag_monitors();

    // 60 Hz base timer; tick() skips frames to enforce the configured tick_rate.
    let blk = RcBlock::new(|_: NonNull<NSTimer>| tick());
    let timer =
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &blk) };
    unsafe {
        let common: &NSRunLoopMode = &*(NSRunLoopCommonModes as *const NSRunLoopMode);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, common);
    }

    unsafe {
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let (): () = msg_send![&*status_item, setVisible: true];
    }

    APP.with(|cell| {
        *cell.borrow_mut() = Some(AppState {
            chars: initial_chars,
            bd_assets,
            pt_assets,
            lg_assets,
            bd_config,
            pt_config,
            lg_config,
            _menu_handler: menu_handler,
            _status_item: status_item,
            _timer: timer,
            _event_monitors: event_monitors,
            debug_menu_char: 0,
            debug_menu_targets: Vec::new(),
            last_speech: None,
            speech_cfg: user_cfg.speech,
            speech_tick: Instant::now(),
            font_size: user_cfg.display.font_size as f64,
            sprite_size: user_cfg.display.sprite_size as f64,
            lang: lang,
            weather: weather_handle,
            weather_cfg: user_cfg.weather,
            win_cache: WinListCache::default(),
            tick_rate_ac: user_cfg.display.tick_rate_ac.max(1),
            tick_rate_battery: user_cfg.display.tick_rate_battery.max(1),
            tick_rate: if crate::power::on_ac_power() {
                user_cfg.display.tick_rate_ac
            } else {
                user_cfg.display.tick_rate_battery
            }.max(1),
            frame_clock: crate::frame_clock::FrameClock::new(),
            vivarium,
            vivi_look: vivarium::LookLoader::load(),
            editor: None,
            vivi_layout,
            library: Default::default(),
            sync: Default::default(),
        });
    });

    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if user_cfg.vivarium.enabled {
                put_in_cage(app, Some(&vivarium::startup::History::load()));
            } else {
                for ch in &app.chars {
                    vivarium::startup::fallback(ch.startup_key.as_deref());
                }
            }
            if std::env::args().any(|arg| arg == "--open-sync-status") {
                if let Err(e) = app.sync.open(&app.lang) {
                    eprintln!("Cannot open Sync Status: {e}");
                }
            }
            if std::env::args().any(|arg| arg == "--open-cage-library") {
                if let Err(e) = app.library.open(&app.lang) {
                    eprintln!("Cannot open cage library: {e}");
                }
            }
            if std::env::args().any(|arg| arg == "--edit-vivarium") {
                editor::open(app, mt);
            }
        }
    });

    // IOKit notification: update tick_rate immediately when AC/battery changes.
    // Registered after APP is initialized so the callback can safely access it.
    crate::power::register_power_notification(power_source_changed);

    unsafe { app.run() };
}
