//! The azul side of the screens: the callbacks (one `on_act` for every tap, the pad's pointer and pinch events, the
//! editor's text fields), the layout function, the timer that lets the connection work, and the window. Each callback
//! only turns what the engine says into an [`Action`] or a [`PadEvent`] and hands it to [`Root`]; what they do is in
//! `ui/mod.rs` and tested there.

use azul::{
    app::AppLogLevel,
    callbacks::{TextAreaOnTextInputCallbackType, TextInputOnTextInputCallbackType},
    dom::{DomNodeId, VirtualKeyCode},
    gesture::{HapticPattern, HapticTarget},
    image::RawImageFormat,
    misc::{Capability, PermissionState},
    option::OptionPixelValue,
    prelude::*,
    str::String as AzString,
    video::VideoFrame,
    widgets::{OnTextInputReturn, TextAreaState, TextInputState, TextInputValid},
};
use azul_review_link::frame::Haptic;
use azul_review_link::limits::{clean_text, MAX_BUTTON_TEXT_CHARS, MAX_LABEL_CHARS};

use super::kit::Cx;
use super::{chrome, Action, EnvSource, PadEvent, Root};
use azul::time::SystemTimeDiff;
use crate::env::{Env, Insets, Lang, Platform};
use crate::layout;
use crate::scan::{Luma, Order};

/// What a tap carries: the app and what to do.
pub struct ActCtx {
    pub root: RefAny,
    pub action: Action,
}

/// The two fields of a quick button in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Label,
    Instruction,
}

/// What a text field of the editor carries.
pub struct FieldCtx {
    pub root: RefAny,
    pub slot: usize,
    pub field: Field,
}

/// A tap (a click, a press of Enter or Space on a focused key): does what the key says.
pub extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut root_ref, action)) = data.downcast_ref::<ActCtx>().map(|c| (c.root.clone(), c.action.clone())) else {
        return Update::DoNothing;
    };
    // a line for a trace (AZ_LOG=info): did the tap reach the key, and which key
    info.log(AppLogLevel::Info, AzString::from(format!("AzCompanion: tap {action:?}").as_str()));
    // "Paste pairing code": the text is on the system clipboard now
    let action = match action {
        Action::PairPaste(_) => Action::PairPaste(clipboard_text(&info)),
        other => other,
    };
    // the system's page of the local network's permission (a system with no such page: the screen says where to look)
    if action == Action::OpenSystemSettings {
        let _opened = info.open_app_settings(Capability::LocalNetwork);
        return Update::DoNothing;
    }
    if action == Action::OpenCameraSettings {
        let _opened = info.open_app_settings(Capability::Camera);
        return Update::DoNothing;
    }
    let Some(mut root) = root_ref.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    // a new phone binds its endpoint (and the system asks about the local network) when the person starts a pairing, not at the start
    if root.wants_connection_for(&action) {
        connect_now(&mut root, &mut info);
    }
    let now = root.now();
    if root.perform(now, action) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// A frame of the camera while the pairing screen scans: a few times a second the codes in it are read, beside the screen's own work, and a
/// later frame brings what they say. That is not logged, it can be the pairing secret.
pub extern "C" fn on_camera_frame(mut data: RefAny, mut info: CallbackInfo, frame: VideoFrame) -> Update {
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    let now = root.now();
    let texts = root.ui.reader.take();
    if !root.ui.reader.is_busy() && root.looks_at_frame(now) {
        let order = match frame.format {
            RawImageFormat::RGBA8 => Some(Order::Rgba),
            RawImageFormat::BGRA8 => Some(Order::Bgra),
            // an NV12 frame begins with its brightness, whatever its colours mean
            RawImageFormat::NV12Rec601Video | RawImageFormat::NV12Rec601Full | RawImageFormat::NV12Rec709Video | RawImageFormat::NV12Rec709Full => Some(Order::Grey),
            _ => None,
        };
        let picture = order.and_then(|order| Luma::of(frame.bytes.as_ref(), frame.width as usize, frame.height as usize, order));
        if let Some(picture) = picture {
            root.ui.reader.start(picture);
        }
    }
    let Some(action) = texts.and_then(|texts| root.scanned(&texts)) else {
        return Update::DoNothing;
    };
    if root.wants_connection_for(&action) {
        connect_now(&mut root, &mut info);
    }
    if root.perform(now, action) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The phone's Back button (and Escape in the simulator): one step back, where there is one.
pub extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if info.get_current_keyboard_state().current_virtual_keycode.into_option() != Some(VirtualKeyCode::Escape) {
        return Update::DoNothing;
    }
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    let Some(action) = root.back_action() else {
        return Update::DoNothing;
    };
    info.prevent_default();
    let now = root.now();
    if root.perform(now, action) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The text the system clipboard holds (empty when it holds none).
fn clipboard_text(info: &CallbackInfo) -> String {
    info.get_system_clipboard().into_option().map(|content| content.plain_text.as_str().to_string()).unwrap_or_default()
}

/// A callback that carries the app and an action, for a node that is no key (a long press on one).
#[must_use]
pub fn with_action(dom: Dom, filter: HoverEventFilter, root: &RefAny, action: Action) -> Dom {
    dom.with_callback(EventFilter::Hover(filter), RefAny::new(ActCtx { root: root.clone(), action }), on_act)
}

// ---- the pad

/// Where the pointer is on the pad (the pad's own layout pixels) and how big the pad is. The engine answers the cursor local
/// to the node the callback sits on, and undoes a transform that paints the screen smaller (the simulator's window on a small
/// screen), so a drag of a given length on the pad is the same drag at every scale.
fn pad_point(info: &CallbackInfo) -> Option<(f32, f32, (f32, f32))> {
    let local = info.get_cursor_relative_to_node().into_option()?;
    let dom = info.get_hit_node().dom;
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(super::remote::PAD_ID));
    if node.into_raw() == 0 {
        return None;
    }
    let rect = info.get_node_rect(DomNodeId { dom, node }).into_option()?;
    Some((local.x, local.y, (rect.size.width, rect.size.height)))
}

fn pad_event(mut data: RefAny, mut info: CallbackInfo, make: impl FnOnce(f32, f32) -> PadEvent) -> Update {
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    let Some((x, y, pad)) = pad_point(&info) else {
        return Update::DoNothing;
    };
    let now = root.now();
    let before = root.ui.pad.live().is_some();
    let changed = root.pad_event(now, make(x, y), pad);
    if root.ui.pad.live().is_some() || before {
        info.prevent_default();
    }
    if changed {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

pub extern "C" fn on_pad_down(data: RefAny, mut info: CallbackInfo) -> Update {
    let node = info.get_hit_node();
    info.capture_pointer(node);
    pad_event(data, info, |x, y| PadEvent::Down { x, y })
}

pub extern "C" fn on_pad_move(data: RefAny, info: CallbackInfo) -> Update {
    pad_event(data, info, |x, y| PadEvent::Move { x, y })
}

pub extern "C" fn on_pad_up(data: RefAny, mut info: CallbackInfo) -> Update {
    info.release_pointer_capture();
    pad_event(data, info, |x, y| PadEvent::Up { x, y })
}

pub extern "C" fn on_pad_secondary(data: RefAny, info: CallbackInfo) -> Update {
    pad_event(data, info, |_, _| PadEvent::Secondary)
}

/// A pinch (a trackpad pinch in the simulator, two fingers on a phone): zooms around the pen.
pub extern "C" fn on_pad_pinch(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(pinch) = info.get_pinch().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    let now = root.now();
    info.prevent_default();
    if root.pad_event(now, PadEvent::Pinch { scale: pinch.scale, began: pinch.began, ended: pinch.ended }, (0.0, 0.0)) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

// ---- the editor's fields

fn field_input(mut data: RefAny, typed: String) -> OnTextInputReturn {
    let Some((mut root_ref, slot, field)) = data.downcast_ref::<FieldCtx>().map(|c| (c.root.clone(), c.slot, c.field)) else {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    };
    let Some(mut root) = root_ref.downcast_mut::<Root>() else {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    };
    let (max, keep_newlines, what) = match field {
        Field::Label => (MAX_LABEL_CHARS, false, "button label"),
        Field::Instruction => (MAX_BUTTON_TEXT_CHARS, true, "button text"),
    };
    let (kept, cut) = clean_text(&typed, max, keep_newlines, what);
    if slot >= root.ui.drafts.len() {
        return OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::No };
    }
    match field {
        Field::Label => {
            root.ui.drafts[slot].0 = kept;
            root.ui.draft_cut[slot].0 = cut.clone();
        }
        Field::Instruction => {
            root.ui.drafts[slot].1 = kept;
            root.ui.draft_cut[slot].1 = cut.clone();
        }
    }
    root.ui.editor_dirty = true;
    // a longer text is refused as it is typed: the field keeps what fitted
    OnTextInputReturn {
        update: Update::RefreshDom,
        valid: if cut.is_some() { TextInputValid::No } else { TextInputValid::Yes },
    }
}

/// The label of a quick button was typed in.
pub extern "C" fn on_label_input(data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    field_input(data, state.get_text().as_str().to_string())
}

/// The instruction of a quick button was typed in.
pub extern "C" fn on_text_input(data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    field_input(data, state.get_text().as_str().to_string())
}

/// The callback type the text field takes.
pub const LABEL_CALLBACK: TextInputOnTextInputCallbackType = on_label_input;
/// The callback type the text field takes.
pub const TEXT_CALLBACK: TextAreaOnTextInputCallbackType = on_text_input;

// ---- the window

/// What the window says the phone is like.
fn window_env(info: &LayoutCallbackInfo) -> Env {
    let (width, height) = (info.get_window_width(), info.get_window_height());
    let safe = info.get_safe_area_insets();
    let px = |v: OptionPixelValue| v.into_option().map_or(0.0, |p| p.to_pixels(0.0, 16.0, 16.0));
    let insets = Insets { top: px(safe.top), right: px(safe.right), bottom: px(safe.bottom), left: px(safe.left) }.held(width, height);
    let platform = if cfg!(target_os = "android") { Platform::Android } else { Platform::Ios };
    Env { width, height, insets, platform, lang: Lang::from_tag(info.get_locale().as_str()) }
}

/// The layout callback: the screens as the state says (the simulator puts them in a phone beside its panel).
pub extern "C" fn layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let mut shared = data.clone();
    let Some(root) = shared.downcast_ref::<Root>() else {
        return Dom::create_body();
    };
    let env = match root.env {
        EnvSource::Fixed(env) => env,
        EnvSource::Window => window_env(&info),
    };
    let ribbon = root.api.view().pen.as_ref().is_some_and(|p| p.return_point.is_some());
    let cx = Cx { root: &root, env: &env, data: &data, z: layout::zones_with(&env, ribbon) };
    let phone = chrome::phone(&cx);
    match &root.sim {
        Some(sim) => crate::sim::wrap(&cx, sim, phone),
        // the phone's own app: the same tree the layout study lays out (a body round the phone), not a bare block as the root
        None => chrome::body(phone),
    }
}

/// The timer that lets the connection work: about 30 times a second it receives, sends and times out, and rebuilds the
/// screens when something they show changed.
pub extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let now = root.now();
    let mut changed = root.tick(now);
    if root.ui.scan.is_some() {
        let state = info.callback_info.get_permission_status(Capability::Camera);
        changed |= root.camera_refused(matches!(state, PermissionState::Denied | PermissionState::Restricted));
    }
    if let Some(buzz) = root.take_haptic() {
        let pattern = match buzz {
            Haptic::Success => HapticPattern::Success,
            Haptic::Warning => HapticPattern::Warning,
            Haptic::Error => HapticPattern::Error,
        };
        info.callback_info.play_haptic(pattern, HapticTarget::System);
    }
    if let Some(mut sim) = root.sim.take() {
        changed |= sim.tick(&mut root, now, &mut info.callback_info);
        root.sim = Some(sim);
    }
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// How often the timer runs.
pub const TICK_MS: u64 = 33;

/// The phone's real connection, made now: the endpoint binds and the local network starts (the system may ask the person about it, the
/// first time). What the start noticed goes to the log (`AZ_LOG=info`) and to the settings screen's connection log.
fn connect_now(root: &mut Root, info: &mut CallbackInfo) {
    let net = crate::net::connect();
    for note in &net.notes {
        info.log(AppLogLevel::Info, AzString::from(format!("AzCompanion: {note}").as_str()));
    }
    root.connect_now(net.api);
}

/// The window is ready: the timer starts and the phone's own app makes its connection. Two things say so, and whichever comes first
/// does it (the second finds it done): the window's creation callback (the desktop shells call it) and the first mount of the screens
/// (`chrome::phone` asks for it; every shell reports a mount). The phones' shells (Android, iOS) never call the creation callback, so
/// an app that waited for it alone would never start its timer: no tick, no connection, a demo that does not walk.
pub extern "C" fn on_window_ready(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(setup) = data.downcast_mut::<Root>().map(|mut root| root.window_setup()) else {
        return Update::DoNothing;
    };
    if setup.timer {
        let timer = Timer::create(data.clone(), tick, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
        info.add_timer(TimerId::unique(), timer);
    }
    if !setup.connect {
        return Update::DoNothing;
    }
    // a phone that was paired with a Mac connects now, not when the library loaded: the window (on Android: the activity) exists, and the
    // system has been asked about the local network when the phone was paired. A phone that was not touches no network until a pairing
    // starts (`on_act`): its first screen, the demo and the settings need none.
    if !crate::net::has_saved_mac() {
        info.log(AppLogLevel::Info, AzString::from("AzCompanion: no Mac is paired: the local network is left alone until a pairing starts"));
        return Update::DoNothing;
    }
    let Some(mut root) = data.downcast_mut::<Root>() else {
        return Update::DoNothing;
    };
    connect_now(&mut root, &mut info);
    Update::RefreshDom
}

/// The window of the phone's own app: the title and the setup on creation; the size is the screen's. The root fills the whole surface
/// (`extend_into_safe_area`): the screens pad themselves by the system's insets (`chrome::phone`), and left to the engine's default, which
/// insets the root by the same amounts, the insets were applied twice: the page started one top inset too low, was one pair of insets taller
/// than the viewport (the emulator, 2026-11-26: a scroll bar on the pairing page, its last line under the navigation bar, a press on the key
/// near the bottom scrolled the page instead of tapping).
#[must_use]
pub fn phone_window_options(title: &str) -> WindowCreateOptions {
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = AzString::from(title);
    window.window_state.flags.extend_into_safe_area = true;
    window.create_callback = Some(Callback::create(on_window_ready)).into();
    window
}

/// The window of the app: the title, the size (a phone's own, or the simulator's), the setup on creation.
#[must_use]
pub fn window_options(title: &str, size: (f32, f32), dpi: u32) -> WindowCreateOptions {
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = AzString::from(title);
    window.window_state.size.dimensions = LogicalSize::create(size.0, size.1);
    window.window_state.size.dpi = dpi;
    window.create_callback = Some(Callback::create(on_window_ready)).into();
    window
}
