//! The call: a dark stage that fills the window in every theme, the tiles on it, and the controls that lie over it.
//!
//! ```text
//! +--------------------------------------------------------------+
//! | 21:14 | 4k7-29q (i)      the banner            [face 5]  _ox |
//! | +------------------+ +------------------+  +---------------+ |
//! | |              (/) | |                  |  | the panel:    | |
//! | |       ( A )      | |       ( B )      |  | chat, people, | |
//! | | Anna             | | Bernd            |  | tools,        | |
//! | +------------------+ +------------------+  | statistics    | |
//! |  a reaction   the captions      [ me ]     +---------------+ |
//! |        ( ^ mic )( ^ cam ) share react cc hand : (leave)  chat people tools |
//! +--------------------------------------------------------------+
//! ```
//!
//! Where the tiles stand is `call_layout`'s, the state of the menus and the pins `call_ui`'s, what the panels hold `ui_panels`'.
//! Every box is placed from the window's size, so the menus know where their buttons are. A phone has the picture edge to edge,
//! five controls at the bottom, and its menus and panels are sheets.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    camera::{CameraConfig, CameraFacing},
    css::Css,
    dom::{AccessibilityInfo, AccessibilityRole},
    image::{ImageRef, RawImageFormat},
    option::OptionString,
    prelude::*,
    screen::{ScreenCaptureConfig, ScreenCaptureSource},
    str::String as AzString,
    vec::U8VecRef,
    widgets::{CameraWidget, ScreenCaptureWidget},
};
use azul_appkit::l10n::{self, label, t, t_args, Arg};

use crate::{
    call_layout::{self, Plan, Rect, Wanted},
    call_ui::{self, About, Device, Popup, REACTIONS},
    ids, keys,
    device_state::DeviceState,
    tiles::{Tile, TileKind},
    ui::{self, Actions, CallView, PanelView, TileView},
    ui_panels,
    ui_parts::{self as parts, face, glyph, menu_line, menu_row, menu_title, tint_of, Key, Look, AMBER, AMBER_INK, INK, QUIET, STAGE, STAGE_GROUND},
};

/// What moves on the stage.
const KEYFRAMES: &str = "\
@keyframes azmove-rise { from { transform: translateY(12px); opacity: 0; } to { transform: translateY(0px); opacity: 1; } }
@keyframes azmove-float { from { transform: translateY(60px); opacity: 0; } to { transform: translateY(0px); opacity: 1; } }
@keyframes azmove-side { from { transform: translateX(48px); opacity: 0; } to { transform: translateX(0px); opacity: 1; } }
@keyframes azmove-sheet { from { transform: translateY(120px); opacity: 0; } to { transform: translateY(0px); opacity: 1; } }
";

/// The row at the top, the row of the bar at the bottom, the edge at the sides.
pub(crate) const TOP: f32 = 56.0;
pub(crate) const BOTTOM: f32 = 88.0;
const EDGE: f32 = 16.0;
/// The bar's height, and the size of a round button.
const BAR: f32 = 64.0;
const ROUND: f32 = 48.0;
/// The arrow beside a device's button.
const ARROW: f32 = 28.0;
const BAR_GAP: f32 = 8.0;
const BAR_PAD: f32 = 10.0;
/// The height of the captions: two lines with their names, the older one is let go when there is no room.
const CAPTIONS: f32 = 116.0;
/// The side panel.
const PANEL: f32 = 360.0;
/// Under this width a desktop's window has a phone's bar: the full one and the group beside it have no room.
const NARROW: f32 = 800.0;

/// The window a call is laid out in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Window {
    pub w: f32,
    pub h: f32,
    pub phone: bool,
    /// The room the OS's window controls take at the top left and at the top right.
    pub left: f32,
    pub right: f32,
    /// How much of the bottom an on-screen keyboard covers.
    pub keyboard: f32,
}

impl Window {
    /// The bar with five controls and sheets instead of menus.
    fn small(&self) -> bool {
        self.phone || self.w < NARROW
    }
}

/// Where the tiles and the panel stand in `window` for what `view` shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Geometry {
    pub plan: Plan,
    pub panel: Option<Rect>,
    /// The picture fills a phone's screen edge to edge.
    pub bleeds: bool,
}

/// See [`Geometry`]: `stage`: a tile stands on the stage; `tiles`: the tiles besides it and this side's own camera; `corner`: where
/// the person wants that one; `captions`: lines stand over the bar, and the tiles make room for them.
#[must_use]
pub(crate) fn geometry(window: &Window, stage: bool, tiles: usize, panel: bool, corner: Option<bool>, captions: bool) -> Geometry {
    let wanted = Wanted { stage, tiles, me: true, corner, phone: window.phone };
    let (w, h) = (window.w, window.h);
    let below = BOTTOM + if captions { CAPTIONS + 8.0 } else { 0.0 };
    if window.small() {
        let sheet = panel.then(|| {
            let height = (h * 0.72).min(h - window.keyboard - 8.0).max(0.0);
            Rect::new(0.0, h - window.keyboard - height, w, height)
        });
        let bleeds = window.phone && !stage && (tiles == 0 || (tiles == 1 && corner != Some(false)));
        let area = if bleeds {
            Rect::new(0.0, 0.0, w, h)
        } else {
            Rect::new(6.0, TOP, w - 12.0, h - TOP - below)
        };
        let mut plan = call_layout::place(area, wanted);
        // this side's small picture stands over the bar, not under it
        if let Some(me) = plan.me.as_mut().filter(|_| bleeds && plan.me_floats) {
            me.y -= BOTTOM;
        }
        return Geometry { plan, panel: sheet, bleeds };
    }
    let taken = if panel { PANEL + EDGE } else { 0.0 };
    let area = Rect::new(EDGE, TOP, w - 2.0 * EDGE - taken, h - TOP - below);
    Geometry {
        plan: call_layout::place(area, wanted),
        panel: panel.then(|| Rect::new(w - PANEL - EDGE, TOP, PANEL, h - TOP - BOTTOM)),
        bleeds: false,
    }
}

// ---- the bar ----

/// A control of the call's bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarControl {
    Mic,
    Camera,
    Share,
    React,
    Captions,
    Hand,
    More,
    Leave,
}

/// The controls of the bar, in order. Sharing the screen is only offered where the system can capture one, reactions, captions and
/// the raised hand only with a call to send them to; a small window keeps five and has the others behind More.
#[must_use]
pub(crate) fn bar_controls(can_share: bool, small: bool) -> Vec<BarControl> {
    if small {
        return vec![BarControl::Mic, BarControl::Camera, BarControl::Hand, BarControl::More, BarControl::Leave];
    }
    let mut bar = vec![BarControl::Mic, BarControl::Camera];
    if can_share {
        bar.push(BarControl::Share);
    }
    bar.extend([BarControl::React, BarControl::Captions, BarControl::Hand, BarControl::More, BarControl::Leave]);
    bar
}

/// How wide a control is.
fn width_of(control: BarControl, small: bool) -> f32 {
    match control {
        BarControl::Mic | BarControl::Camera if !small => ROUND + ARROW,
        BarControl::More if !small => 36.0,
        BarControl::Leave => 68.0,
        _ => ROUND,
    }
}

/// Where the bar stands, and the left edge and the width of each control in it.
#[must_use]
pub(crate) fn bar_places(window: &Window, controls: &[BarControl], corner: f32) -> (Rect, Vec<(f32, f32)>) {
    let small = window.small();
    let widths: Vec<f32> = controls.iter().map(|c| width_of(*c, small)).collect();
    let bar_w = widths.iter().sum::<f32>() + BAR_GAP * (widths.len().max(1) - 1) as f32 + 2.0 * BAR_PAD;
    let middle = (window.w - bar_w) / 2.0;
    // beside the group in the corner; a window with no room for both in the middle has the bar at the left
    let x = middle.min(window.w - corner - bar_w - 2.0 * EDGE).max(0.0);
    let bar = Rect::new(x, window.h - BAR - 12.0, bar_w, BAR);
    let mut left = x + BAR_PAD;
    let places = widths
        .into_iter()
        .map(|w| {
            let at = left;
            left += w + BAR_GAP;
            (at, w)
        })
        .collect();
    (bar, places)
}

/// The microphone is wanted and gives nothing: refused by the system, none is there, or no sound comes.
fn mic_trouble(view: &CallView) -> bool {
    view.microphone.is_trouble()
}

/// A device's button with the arrow that opens its menu, in one plate.
#[allow(clippy::too_many_arguments)]
fn device_group(
    data: &RefAny,
    window: &Window,
    key: Key<'_>,
    callback: ButtonOnClickCallbackType,
    menu: (AzString, &str, ButtonOnClickCallbackType),
    open: bool,
) -> Dom {
    if window.small() {
        return key.dom(data, callback);
    }
    let (id, name, on_menu) = menu;
    let arrow = Key {
        id,
        icon: if open { "expand_more" } else { "expand_less" },
        name: t(name),
        command: None,
        look: Look::Bare,
        on: Some(open),
        mark: None,
        w: ARROW,
        h: ROUND,
        tip_above: true,
    };
    Dom::create_div()
        .with_css(
            format!(
                "display: flex; flex-direction: row; align-items: center; flex-shrink: 0; width: {:.0}px; height: {ROUND:.0}px; \
                 border-radius: {:.0}px; background: #282b2f;",
                ROUND + ARROW,
                ROUND / 2.0
            )
            .as_str(),
        )
        .with_child(arrow.dom(data, on_menu))
        .with_child(key.dom(data, callback))
}

/// The microphone's button: what a click does, slashed and rose while it is off, marked when no sound comes.
#[must_use]
pub(crate) fn mic_key(view: &CallView, size: f32) -> Key<'static> {
    Key {
        id: ids::MIC,
        icon: if view.mic { "mic" } else { "mic_off" },
        name: ui::mic_label(view.mic),
        command: Some(keys::Command::ToggleMic),
        look: if view.mic { Look::Plain } else { Look::Off },
        on: None,
        mark: mic_trouble(view).then(|| String::from("!")),
        w: size,
        h: size,
        tip_above: true,
    }
}

/// The camera's button.
#[must_use]
pub(crate) fn cam_key(view: &CallView, size: f32) -> Key<'static> {
    Key {
        id: ids::CAM,
        icon: if view.cam { "videocam" } else { "videocam_off" },
        name: ui::cam_label(view.cam, view.cam_culled),
        command: Some(keys::Command::ToggleCamera),
        look: if view.cam { Look::Plain } else { Look::Off },
        on: None,
        mark: view.camera.is_trouble().then(|| String::from("!")),
        w: size,
        h: size,
        tip_above: true,
    }
}

/// One control of the bar.
fn control(view: &CallView, data: &RefAny, actions: &Actions, window: &Window, item: BarControl) -> Dom {
    let popup = view.call.popup;
    let switch = |id, icon, name: String, command, on: bool| Key {
        id,
        icon,
        name,
        command: Some(command),
        look: if on { Look::Lit } else { Look::Plain },
        on: Some(on),
        mark: None,
        w: ROUND,
        h: ROUND,
        tip_above: true,
    };
    match item {
        BarControl::Mic => device_group(
            data,
            window,
            mic_key(view, ROUND),
            actions.mic,
            (ids::MIC_MENU, "azmeet-sound-devices", call_ui::on_mic_menu),
            popup == Some(Popup::Mic),
        ),
        BarControl::Camera => device_group(
            data,
            window,
            cam_key(view, ROUND),
            actions.cam,
            (ids::CAM_MENU, "azmeet-camera-devices", call_ui::on_camera_menu),
            popup == Some(Popup::Camera),
        ),
        BarControl::Share => {
            let name = t(if view.screen_on { "azmeet-stop-sharing" } else { "azmeet-share-screen" });
            switch(ids::SHARE, "present_to_all", name, keys::Command::ToggleShare, view.screen_on).dom(data, actions.share)
        }
        BarControl::React => switch(ids::REACT, "mood", t("azmeet-react"), keys::Command::Reactions, popup == Some(Popup::React))
            .dom(data, call_ui::on_react_menu),
        BarControl::Captions => switch(
            ids::TRANSCRIBE,
            "closed_caption",
            crate::ui_transcribe::button_words(view.transcribe.on),
            keys::Command::ToggleCaptions,
            view.transcribe.on,
        )
        .dom(data, actions.transcribe),
        BarControl::Hand => {
            let name = t(if view.call.hand { "azmeet-lower-hand" } else { "azmeet-raise-hand" });
            switch(ids::HAND, "back_hand", name, keys::Command::ToggleHand, view.call.hand).dom(data, call_ui::on_hand)
        }
        BarControl::More => Key {
            id: ids::MORE,
            icon: "more_vert",
            name: t("azmeet-more"),
            command: None,
            look: Look::Plain,
            on: Some(popup == Some(Popup::More)),
            mark: None,
            w: width_of(item, window.small()),
            h: ROUND,
            tip_above: true,
        }
        .dom(data, call_ui::on_more_menu),
        BarControl::Leave => Key {
            id: ids::LEAVE,
            icon: "call_end",
            name: t("azmeet-leave"),
            command: Some(keys::Command::Leave),
            look: Look::Leave,
            on: None,
            mark: None,
            w: width_of(item, window.small()),
            h: ROUND,
            tip_above: true,
        }
        .dom(data, actions.leave),
    }
}

/// The chat's, the people's and the tools' button: lit while their panel is open.
fn panel_keys(view: &CallView, tip_above: bool) -> [(Key<'static>, ButtonOnClickCallbackType); 3] {
    let key = move |id, icon, name: &str, command, panel: PanelView, mark: Option<String>| Key {
        id,
        icon,
        name: t(name),
        command: Some(command),
        look: if view.panel == panel { Look::Lit } else { Look::Bare },
        on: Some(view.panel == panel),
        mark,
        w: 44.0,
        h: 44.0,
        tip_above,
    };
    let unread = (view.chat_unread > 0 && view.panel != PanelView::Chat).then(|| crate::nav::badge(view.chat_unread as usize));
    [
        (key(ids::CHAT_BUTTON, "chat", "azmeet-tab-chat", keys::Command::Chat, PanelView::Chat, unread), call_ui::on_chat_panel),
        (
            key(ids::PEOPLE_BUTTON, "group", "azmeet-tab-people", keys::Command::People, PanelView::People, None),
            call_ui::on_people_panel,
        ),
        (key(ids::TOOLS_BUTTON, "category", "azmeet-tools", keys::Command::Tools, PanelView::Tools, None), call_ui::on_tools_panel),
    ]
}

/// The controls fade with the pointer at rest.
fn fade(view: &CallView) -> &'static str {
    if view.call.idle {
        "opacity: 0; animation: opacity 240ms ease-out;"
    } else {
        "opacity: 1; animation: opacity 240ms ease-out;"
    }
}

/// The group in the lower right corner, as wide as three buttons.
const CORNER: f32 = 3.0 * 44.0 + 2.0 * 6.0 + 16.0;

// ---- the call ----

/// The whole call for `window`, its boxes as `geometry` places them.
#[must_use]
pub(crate) fn call(view: &CallView, data: &RefAny, actions: &Actions, window: &Window, geometry: &Geometry) -> Dom {
    let small = window.small();
    let mut root = Dom::create_div()
        .with_id(ids::CALL)
        .with_component_css(Css::from_string(KEYFRAMES))
        .with_css(
            format!(
                "position: relative; width: 100%; height: 100%; flex-grow: 1; min-height: 0px; overflow: hidden; background: {STAGE}; \
                 color: {INK}; {}",
                parts::CALL_FACE
            )
            .as_str(),
        )
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseMove), data.clone(), call_ui::on_move)
        .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), data.clone(), call_ui::on_move_out);
    // The captures without a picture on the stage stand first, so no change of the stage mounts them anew: the microphone (a test
    // clip records while the call is muted, too), and this side's screen while there is no room for its tile: it is still sent.
    let mut capture = Dom::create_div().with_css("position: absolute; left: 0px; top: 0px; width: 1px; height: 1px; overflow: hidden;");
    if (view.mic || view.sound_check.records()) && !view.tone_mic {
        capture.add_child(ui::microphone(view, data));
    }
    if let Some(screen) = screen_without_a_place(view, geometry) {
        capture.add_child(own_picture(view, screen, data, Rect::new(0.0, 0.0, 1.0, 1.0)));
    }
    root.add_child(capture);
    root.add_child(tiles(view, data, window, geometry));
    // The strip a window is moved by, under what stands on it.
    if !window.phone {
        root.add_child(Dom::create_div().with_css(
            format!(
                "position: absolute; left: 0px; top: 0px; width: {:.0}px; height: 40px; -azul-app-region: drag;",
                (window.w - window.right).max(0.0)
            )
            .as_str(),
        ));
    }
    root.add_child(reactions(view, window, geometry));
    if let Some(captions) = captions(view, window, geometry) {
        root.add_child(captions);
    }
    root.add_child(top_left(view, data, window));
    root.add_child(top_right(view, data, window));
    let controls = bar_controls(ui::can_share_screen(), small);
    let (bar, places) = bar_places(window, &controls, if small { 0.0 } else { CORNER });
    let mut row = Dom::create_div()
        .with_id(ids::BAR)
        .with_css(format!("{} {}", parts::plate_css(bar), fade(view)).as_str());
    for item in &controls {
        row.add_child(control(view, data, actions, window, *item));
    }
    root.add_child(row);
    if !small {
        let corner = Rect::new(window.w - EDGE - CORNER, bar.y, CORNER, BAR);
        let mut group = Dom::create_div()
            .with_css(format!("{} gap: 6px; {}", parts::plate_css(corner), fade(view)).as_str());
        for (key, callback) in panel_keys(view, true) {
            group.add_child(key.dom(data, callback));
        }
        root.add_child(group);
    }
    // Over the faded controls, under what does not fade.
    if view.call.idle {
        root.add_child(scrim(data, call_ui::on_wake));
    }
    let top = if small { TOP } else { 12.0 };
    if let Some(banner) = crate::ui_transcribe::banner(view, window.w, top) {
        root.add_child(banner);
    }
    if let Some(cards) = cards(view, data, actions, window, geometry) {
        root.add_child(cards);
    }
    if let Some(r) = geometry.panel {
        if small {
            root.add_child(scrim(data, call_ui::on_shut_panel));
        }
        root.add_child(ui_panels::panel(view, data, actions, r, small));
    }
    if let Some(popup) = view.call.popup {
        root.add_child(scrim(data, call_ui::on_shut_menu));
        root.add_child(menu(view, data, actions, window, popup, &controls, &places, bar, own_place(geometry)));
    }
    root
}

/// Whether this side's own tile lies in the corner; `None` while there is nothing to choose (alone, a stage with its filmstrip).
fn own_place(geometry: &Geometry) -> Option<bool> {
    (geometry.plan.stage.is_none() && !geometry.plan.tiles.is_empty()).then_some(geometry.plan.me_floats)
}

/// What lies between a menu and the stage: a click on it shuts the menu. Over the faded controls it brings them back.
fn scrim(data: &RefAny, shut: ButtonOnClickCallbackType) -> Dom {
    Dom::create_div()
        .with_id(ids::SCRIM)
        .with_css("position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; background: rgba(0, 0, 0, 0.01);")
        .with_callback(EventFilter::Hover(HoverEventFilter::Click), data.clone(), shut)
}

// ---- the tiles ----

/// The layer of the tiles: the stage first, then the others in order, the count of the rest, this side's own last (it lies over
/// the others).
fn tiles(view: &CallView, data: &RefAny, window: &Window, geometry: &Geometry) -> Dom {
    let plan = &geometry.plan;
    let mut layer = Dom::create_div().with_css("position: absolute; left: 0px; top: 0px; width: 100%; height: 100%;");
    if let (Some(r), Some(t)) = (plan.stage, &view.stage) {
        layer.add_child(tile(view, t, data, window, geometry, r, false));
    }
    let (own, others) = split(view);
    for (r, t) in plan.tiles.iter().zip(others.iter().copied()) {
        layer.add_child(tile(view, t, data, window, geometry, *r, false));
    }
    if let Some((r, _)) = plan.more {
        layer.add_child(more_tile(data, r, &without_a_place(&others, plan.tiles.len())));
    }
    if let (Some(r), Some(t)) = (plan.me, own) {
        layer.add_child(tile(view, t, data, window, geometry, r, true));
    }
    layer
}

/// This side's own camera, and the other tiles besides the stage, in order: the shared screens before the people, this side's first,
/// so that they are the last to go without a place.
#[must_use]
pub(crate) fn split(view: &CallView) -> (Option<&TileView>, Vec<&TileView>) {
    let own = |t: &&TileView| t.me && t.kind() == TileKind::Camera;
    let mut others: Vec<&TileView> = view.tiles.iter().filter(|t| !own(t)).collect();
    others.sort_by_key(|t| (t.kind() == TileKind::Camera, !t.me));
    (view.tiles.iter().find(own), others)
}

/// The names of the people whose tiles come after the first `shown` of `others`, each once.
fn without_a_place<'a>(others: &[&'a TileView], shown: usize) -> Vec<&'a str> {
    let mut people: Vec<(u64, &str)> = Vec::new();
    for t in others.iter().skip(shown) {
        if people.iter().all(|(key, _)| *key != t.tile.key) {
            people.push((t.tile.key, t.name.as_str()));
        }
    }
    people.into_iter().map(|(_, name)| name).collect()
}

/// This side's shared screen while there is no room for its tile.
#[must_use]
fn screen_without_a_place<'a>(view: &'a CallView, geometry: &Geometry) -> Option<&'a TileView> {
    let (_, others) = split(view);
    others.into_iter().skip(geometry.plan.tiles.len()).find(|t| t.me && t.kind() == TileKind::Screen)
}

/// One tile in its box: the picture or the person's round face on their colour, the name at the lower left, the sign of the
/// microphone at the upper right, the ring while they speak.
fn tile(view: &CallView, t: &TileView, data: &RefAny, window: &Window, geometry: &Geometry, r: Rect, own: bool) -> Dom {
    let floats = own && geometry.plan.me_floats;
    let bleeds = geometry.bleeds && !floats;
    // a name keeps clear of the own tile in the corner (`call_layout::NAME_PART`), with the room beside it
    let part = if geometry.plan.me_floats && !own { call_layout::NAME_PART - 0.06 } else { 0.86 };
    let small = r.w < 260.0;
    let radius = match (bleeds, small) {
        (true, _) => 0.0,
        (_, true) => 12.0,
        _ => 20.0,
    };
    let tint = tint_of(&t.name);
    let ground = if t.shows_picture(view) {
        String::from("background: #000000;")
    } else {
        format!("background: radial-gradient(ellipse farthest-side at 58% 66%, {} 0%, {} 100%);", tint.middle, tint.edge)
    };
    let shadow = if floats { "box-shadow: 0px 6px 20px rgba(0, 0, 0, 0.45);" } else { "" };
    let about = |what: Tile| RefAny::new(About { app: data.clone(), what });
    let mut dom = Dom::create_div()
        .with_id(AzString::from(ui::tile_id(t).as_str()))
        .with_css(
            format!(
                "{} border-radius: {radius:.0}px; overflow: hidden; {ground} {shadow} display: flex; flex-direction: column; \
                 align-items: center; justify-content: center; color: {INK};",
                parts::at(r)
            )
            .as_str(),
        )
        .with_accessibility_info(AccessibilityInfo::named(ui::tile_label(t).as_str(), AccessibilityRole::Grouping))
        .with_child(picture(view, t, data, r));
    // The ring lies over the picture and is always there, so that who speaks changes a colour and nothing else.
    let ring = if t.speaking { parts::VOICE } else { "transparent" };
    dom.add_child(Dom::create_div().with_css(
        format!(
            "position: absolute; left: 0px; top: 0px; width: {:.1}px; height: {:.1}px; box-sizing: border-box; border: {}px solid {ring}; \
             border-radius: {radius:.0}px;",
            r.w,
            r.h,
            if small { 2 } else { 3 }
        )
        .as_str(),
    ));
    let top = if bleeds { TOP } else { if small { 8.0 } else { 14.0 } };
    dom.add_child(signs(view, t, data, window, small, top));
    // the name of a picture that fills a phone's screen stands over the bar
    dom.add_child(name_sign(view, t, small, part, if bleeds { BOTTOM + 8.0 } else { if small { 8.0 } else { 14.0 } }));
    if !t.me {
        dom = dom
            .with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), about(t.tile), call_ui::on_tile_enter)
            .with_callback(EventFilter::Hover(HoverEventFilter::MouseLeave), about(t.tile), call_ui::on_tile_leave);
    }
    dom
}

/// The upper right corner of a tile: the pin while the pointer is on the tile, and the microphone's sign.
fn signs(view: &CallView, t: &TileView, data: &RefAny, window: &Window, small: bool, top: f32) -> Dom {
    let side = if small { 8.0 } else { 14.0 };
    let mut row = Dom::create_div().with_css(
        format!("position: absolute; right: {side:.0}px; top: {top:.0}px; display: flex; flex-direction: row; align-items: center; gap: 6px;")
            .as_str(),
    );
    let pinned = view.call.pinned == Some(t.tile.key) && t.kind() == TileKind::Camera;
    let px = if small { 26.0 } else { 34.0 };
    if !t.me && !window.phone && t.kind() == TileKind::Camera && view.call.hover == Some(t.tile) {
        let key = Key {
            id: ids::PIN,
            icon: "push_pin",
            name: t_args(if pinned { "azmeet-unpin" } else { "azmeet-pin" }, &[("name", Arg::from(ui::person_name(&t.name)))]),
            command: None,
            look: if pinned { Look::Lit } else { Look::Plain },
            on: Some(pinned),
            mark: None,
            w: px,
            h: px,
            tip_above: false,
        };
        row.add_child(key.dom(&RefAny::new(About { app: data.clone(), what: t.tile }), call_ui::on_pin));
    }
    if t.kind() == TileKind::Camera {
        let sign = if t.muted {
            Some(("mic_off", "background: rgba(12, 13, 15, 0.55); color: #ffffff;"))
        } else if t.speaking {
            Some(("graphic_eq", "background: #a8c9ff; color: #0c2a57;"))
        } else {
            None
        };
        if let Some((icon, css)) = sign {
            row.add_child(
                Dom::create_div()
                    .with_css(
                        format!(
                            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 0; width: \
                             {px:.0}px; height: {px:.0}px; border-radius: {:.0}px; {css}",
                            px / 2.0
                        )
                        .as_str(),
                    )
                    .with_child(glyph(icon, if small { 15 } else { 19 }, "")),
            );
        }
    }
    row
}

/// The lower left corner of a tile: the pin of who is pinned, the name on `part` of the width at most; a raised hand makes it an
/// amber pill.
fn name_sign(view: &CallView, t: &TileView, small: bool, part: f32, bottom: f32) -> Dom {
    let side = if small { 8 } else { 14 };
    let on_picture = t.shows_picture(view);
    let look = if t.hand {
        format!("background: {AMBER}; color: {AMBER_INK}; padding: 4px 10px;")
    } else if on_picture {
        String::from("background: rgba(12, 13, 15, 0.5); color: #ffffff; padding: 3px 10px;")
    } else {
        String::from("color: #ffffff; padding: 3px 2px;")
    };
    let mut row = Dom::create_div().with_css(
        format!(
            "position: absolute; left: {side}px; bottom: {bottom:.0}px; max-width: {:.0}%; display: flex; flex-direction: row; align-items: \
             center; gap: 6px; border-radius: 14px; box-sizing: border-box; {look}",
            part * 100.0
        )
        .as_str(),
    );
    if t.hand {
        row.add_child(glyph("back_hand", if small { 14 } else { 17 }, ""));
    }
    if view.call.pinned == Some(t.tile.key) && !t.me {
        row.add_child(glyph("push_pin", if small { 13 } else { 16 }, ""));
    }
    row.with_child(
        Dom::create_span_with_text(ui::tile_name(t).as_str()).with_css(
            format!(
                "font-size: {}rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px;",
                if small { 0.8125 } else { 1.0 }
            )
            .as_str(),
        ),
    )
}

/// The size of the round face in a tile of `r`.
fn face_px(r: Rect) -> f32 {
    (r.w.min(r.h) * 0.36).clamp(32.0, 132.0)
}

/// The tile that counts the people there is no room for: the first of their faces, and how many they are. It opens the people.
fn more_tile(data: &RefAny, r: Rect, names: &[&str]) -> Dom {
    let words = t_args("azmeet-others", &[("count", Arg::from(names.len().to_string()))]);
    let px = (face_px(r) * 0.8).max(28.0);
    let mut faces = Dom::create_div().with_css("display: flex; flex-direction: row; align-items: center; justify-content: center;");
    for (i, name) in names.iter().take(3).enumerate() {
        let lap = if i == 0 { 0.0 } else { -px * 0.3 };
        faces.add_child(
            Dom::create_div()
                .with_css(format!("margin-left: {lap:.0}px; border: 2px solid #26292d; border-radius: {:.0}px;", px / 2.0 + 2.0).as_str())
                .with_child(face(name, px)),
        );
    }
    azul_appkit::edit_line::plain_key(
        format!(
            "{} display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 10px; padding: 0px; margin: 0px; \
             border: none; border-radius: {}px; background: #26292d; color: {INK}; :hover {{ background: #30343a; }}",
            parts::at(r),
            if r.w < 260.0 { 12 } else { 20 }
        )
        .as_str(),
        AzString::from(words.as_str()),
        data.clone(),
        call_ui::on_people_panel,
        vec![faces, Dom::create_span_with_text(words.as_str()).with_css("font-size: 0.875rem; white-space: nowrap;")],
    )
    .with_id(ids::MORE_PEOPLE)
}

/// A picture that fills its tile.
const COVER: &str = "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; object-fit: cover;";
/// A shared screen is shown whole.
const CONTAIN: &str = "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; object-fit: contain;";
/// This side's own camera, turned as a mirror shows it (what the others get never is).
const MIRRORED: &str = " transform: scaleX(-1);";

/// A tile narrower than this has no room for words, px.
const SMALL_TILE: f32 = 260.0;

/// Words in the middle of a tile.
fn words(s: &str) -> Dom {
    Dom::create_span_with_text(s).with_css("font-size: 0.875rem; padding: 0px 20px; text-align: center; color: #d5d8dc;")
}

/// What a tile shows: the stream's picture, this side's own capture, or the round face.
fn picture(view: &CallView, t: &TileView, data: &RefAny, r: Rect) -> Dom {
    let css = match t.kind() {
        TileKind::Camera => COVER,
        TileKind::Screen => CONTAIN,
    };
    if let Some(still) = &t.still {
        return Dom::create_image(still.clone()).with_css(css).with_accessibility_name(ui::tile_label(t).as_str());
    }
    if t.me {
        return own_picture(view, t, data, r);
    }
    match &t.marker {
        Some(marker) => Dom::create_image(ImageRef::null_image(2, 2, RawImageFormat::RGBA8, U8VecRef::from(&[][..])))
            .with_marker(OptionString::Some(AzString::from(marker.as_str())))
            .with_css(css)
            .with_accessibility_name(ui::tile_label(t).as_str()),
        None if t.kind() == TileKind::Screen => words(&l10n::t("azmeet-screen-coming")),
        None => face(&t.name, face_px(r)),
    }
}

/// This side's own camera or screen: the capture widget (whose consumers cut every rendition someone shows - nothing is captured for
/// nobody; the camera mirrored when the settings say so), the test pattern's still, or the round face.
pub(crate) fn own_picture(view: &CallView, t: &TileView, data: &RefAny, r: Rect) -> Dom {
    let own = |css: &str| {
        let mut css = String::from(css);
        if view.mirror {
            css.push_str(MIRRORED);
        }
        css
    };
    match t.kind() {
        // A refused camera is told, not shown as a black box.
        TileKind::Camera if ui::camera_refused(view) => {
            if r.w < SMALL_TILE {
                face(&t.name, face_px(r))
            } else {
                words(&l10n::t("azmeet-camera-denied"))
            }
        }
        TileKind::Camera if view.cam && !view.pattern_video => {
            let mut camera = CameraWidget::create(CameraConfig {
                facing: match view.settings.camera_choice {
                    1 => CameraFacing::Back,
                    2 => CameraFacing::External,
                    _ => CameraFacing::Front,
                },
                output_format: crate::VIDEO_FORMAT,
                ..CameraConfig::default()
            });
            for height in &view.camera_renditions {
                camera = camera.with_consumer(crate::feed_consumer(crate::CAMERA_TRACK, *height));
            }
            let picture = camera
                .with_consumer(crate::watch_consumer())
                .with_on_consumer_frame(data.clone(), crate::send_feed_frame)
                .dom()
                .with_css(own(COVER).as_str())
                .with_accessibility_name(label("azmeet-camera"));
            // The words lie over the camera, which stays where it is and is looked for again.
            let mut over = Dom::create_div().with_css("position: absolute; left: 0px; right: 0px; bottom: 16px; display: flex; justify-content: center;");
            if view.camera.is_trouble() && r.w >= SMALL_TILE {
                over.add_child(words(&l10n::t("azmeet-camera-no-picture")));
            }
            Dom::create_div()
                .with_css("position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; overflow: hidden;")
                .with_child(picture)
                .with_child(over)
        }
        TileKind::Camera if view.cam => match &view.pattern_still {
            Some(still) => Dom::create_image(still.clone())
                .with_css(own(COVER).as_str())
                .with_accessibility_name(label("azmeet-pattern")),
            None => words(&l10n::t("azmeet-pattern")),
        },
        TileKind::Camera => face(&t.name, face_px(r)).with_accessibility_name(label("azmeet-camera-is-off")),
        TileKind::Screen if view.pattern_video => words(&l10n::t("azmeet-screen-pattern")),
        TileKind::Screen => {
            let mut screen = ScreenCaptureWidget::create(ScreenCaptureConfig {
                source: view.call.share_display.map_or(ScreenCaptureSource::PrimaryDisplay, ScreenCaptureSource::DisplayId),
                output_format: crate::VIDEO_FORMAT,
                ..ScreenCaptureConfig::default()
            });
            for height in &view.screen_renditions {
                screen = screen.with_consumer(crate::feed_consumer(crate::SCREEN_TRACK, *height));
            }
            screen
                .with_on_consumer_frame(data.clone(), crate::send_feed_frame)
                .dom()
                .with_css(CONTAIN)
                .with_accessibility_name(label("azmeet-your-screen"))
        }
    }
}

// ---- the top ----

/// The time, the room's code and its details.
fn top_left(view: &CallView, data: &RefAny, window: &Window) -> Dom {
    let mut row = Dom::create_div().with_css(
        format!(
            "position: absolute; left: {:.0}px; top: 6px; height: 44px; display: flex; flex-direction: row; align-items: center; gap: \
             10px; {}",
            window.left + EDGE,
            fade(view)
        )
        .as_str(),
    );
    let line = |s: &str| Dom::create_span_with_text(s).with_css("font-size: 1rem; white-space: nowrap; color: #ffffff;");
    if !window.phone {
        row = row
            .with_child(line(&view.call.clock).with_id(ids::CLOCK))
            .with_child(Dom::create_div().with_css("width: 1px; height: 16px; flex-shrink: 0; background: #6b7076;"));
    }
    let title = view.room_title.clone().unwrap_or_else(|| t("azmeet-direct-title"));
    row = row.with_child(line(&title).with_id(ids::MEETING_CODE));
    let open = view.call.popup == Some(Popup::Details);
    let info = Key {
        id: ids::DETAILS_BUTTON,
        icon: "info_outline",
        name: t("azmeet-details"),
        command: Some(keys::Command::Details),
        look: if open { Look::Lit } else { Look::Bare },
        on: Some(open),
        mark: None,
        w: 36.0,
        h: 36.0,
        tip_above: false,
    };
    row.with_child(info.dom(data, call_ui::on_details))
}

/// Who is here: a face and the number of people; a phone has the chat beside it.
fn top_right(view: &CallView, data: &RefAny, window: &Window) -> Dom {
    // a box of its own width at the right edge: the row in it ends at the window controls
    let w = 180.0_f32.min(window.w / 2.0);
    let mut row = Dom::create_div().with_css(
        format!(
            "position: absolute; left: {:.0}px; width: {w:.0}px; top: 8px; height: 40px; display: flex; flex-direction: row; align-items: \
             center; justify-content: flex-end; gap: 8px; {}",
            window.w - window.right - if window.small() { 8.0 } else { EDGE } - w,
            fade(view)
        )
        .as_str(),
    );
    if window.small() {
        let [(chat, on_chat), ..] = panel_keys(view, false);
        row.add_child(Key { w: 40.0, h: 40.0, ..chat }.dom(data, on_chat));
    }
    let count = view.people.len();
    let who = view.people.iter().find(|p| !p.me).or(view.people.first()).map_or("", |p| p.name.as_str());
    let name = t_args("azmeet-people-count", &[("count", Arg::from(count))]);
    let pill = azul_appkit::edit_line::plain_key(
        "display: flex; flex-direction: row; align-items: center; gap: 8px; height: 40px; padding: 0px 14px 0px 5px; margin: 0px; border: \
         none; border-radius: 20px; background: #26292d; color: #eceef0; :hover { background: #383c42; }",
        AzString::from(name.as_str()),
        data.clone(),
        call_ui::on_people_panel,
        vec![
            face(who, 30.0),
            Dom::create_span_with_text(count.to_string().as_str()).with_css("font-size: 0.9375rem;"),
        ],
    )
    .with_id(ids::PEOPLE_COUNT);
    row.with_child(parts::with_tip(pill, &name, false))
}

/// What the call must say or ask now, one card under the other: a line of the service, the question of the transcript, who asks to
/// join.
fn cards(view: &CallView, data: &RefAny, actions: &Actions, window: &Window, geometry: &Geometry) -> Option<Dom> {
    let mut rows = Vec::new();
    if !view.notice.is_empty() {
        rows.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px; min-width: 0px;")
                .with_child(
                    ui::text(&view.notice, "font-size: 0.875rem; flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;")
                        .with_id(ids::NOTICE_BAR),
                )
                .with_child(parts::icon_button(&STAGE_GROUND, INK, ids::NOTICE_SHUT, "close", &t("azmeet-close"), data, call_ui::on_shut_notice)),
        );
    }
    rows.extend(crate::ui_transcribe::rows(view, data, actions));
    // the open people panel has them at its top
    if !view.knocks.is_empty() && view.panel != PanelView::People {
        rows.push(ui::knocks_dom(&STAGE_GROUND, &view.knocks, data, actions));
    }
    if rows.is_empty() {
        return None;
    }
    let taken = geometry.panel.filter(|_| !window.small()).map_or(0.0, |r| r.w + EDGE);
    let free = window.w - taken;
    let w = (free - 24.0).clamp(0.0, 460.0);
    let top = if window.small() && !view.transcribe.banner.is_empty() { TOP + 40.0 } else { TOP + 8.0 };
    let mut column = Dom::create_div().with_id(ids::CARDS).with_css(
        format!(
            "position: absolute; left: {:.0}px; top: {top:.0}px; width: {w:.0}px; display: flex; flex-direction: column; gap: 8px; \
             -azul-animation-in: azmove-rise 160ms ease-out;",
            (free - w) / 2.0
        )
        .as_str(),
    );
    for row in rows {
        column.add_child(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: column; box-sizing: border-box; width: 100%; padding: 8px 8px 8px 16px; border-radius: \
                     16px; background: #26292d; color: #eceef0; box-shadow: 0px 6px 20px rgba(0, 0, 0, 0.5);",
                )
                .with_child(row),
        );
    }
    Some(column)
}

// ---- what flies over the stage ----

/// How far over the window's lower edge the reactions at `left` stand: over the name of the lowest tile there.
#[must_use]
fn above_the_names(window: &Window, geometry: &Geometry, left: f32) -> f32 {
    const NAME: f32 = 54.0;
    let plan = &geometry.plan;
    let shown = plan.stage.iter().chain(&plan.tiles).chain(plan.me.iter().filter(|_| !plan.me_floats));
    let under = shown.filter(|r| r.x < left + 160.0).map(|r| r.y + r.h).fold(0.0_f32, f32::max);
    // a picture that fills a phone has its name over the bar
    let lowest = if geometry.bleeds { window.h - BOTTOM } else { under };
    if lowest > 0.0 {
        window.h - lowest + NAME
    } else {
        BOTTOM + NAME
    }
}

/// The reactions at the lower left, the newest lowest.
fn reactions(view: &CallView, window: &Window, geometry: &Geometry) -> Dom {
    let left = if window.small() { 12.0 } else { 32.0 };
    let mut column = Dom::create_div().with_css(
        format!(
            "position: absolute; left: {:.0}px; bottom: {:.0}px; display: flex; flex-direction: column; align-items: flex-start; gap: 8px;",
            left,
            above_the_names(window, geometry, left)
        )
        .as_str(),
    );
    for flying in &view.call.reactions {
        let Some(reaction) = REACTIONS.get(flying.kind) else {
            continue;
        };
        let who = if flying.who.is_empty() { t("azmeet-you") } else { ui::person_name(&flying.who) };
        column.add_child(
            Dom::create_div()
                .with_id(AzString::from(format!("{}{}", ids::REACTION_PREFIX, flying.serial).as_str()))
                .with_css(
                    "display: flex; flex-direction: row; align-items: center; gap: 10px; padding: 6px 16px 6px 8px; border-radius: 24px; \
                     background: rgba(29, 31, 34, 0.92); -azul-animation-in: azmove-float 320ms ease-out;",
                )
                .with_accessibility_name(AzString::from(format!("{who}: {}", t(reaction.name)).as_str()))
                .with_child(glyph(reaction.icon, 32, &format!("color: {};", reaction.colour)))
                .with_child(ui::text(
                    &who,
                    "font-size: 0.875rem; max-width: 220px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: #eceef0;",
                )),
        );
    }
    column
}

/// Whether the captions stand over the bar.
#[must_use]
pub(crate) fn shows_captions(view: &CallView) -> bool {
    view.transcribe.on && !view.call.captions.is_empty()
}

/// The end of a long utterance: about a line of the captions.
#[must_use]
fn last_words(said: &str) -> String {
    const CHARS: usize = 78;
    let count = said.chars().count();
    if count <= CHARS {
        return said.to_string();
    }
    let tail: String = said.chars().skip(count - CHARS).collect();
    // from the next whole word on
    let words = tail.split_once(' ').map_or(tail.as_str(), |(_, rest)| rest);
    format!("\u{2026}{words}")
}

/// The captions over the bar: who said what, the last lines.
fn captions(view: &CallView, window: &Window, geometry: &Geometry) -> Option<Dom> {
    if !shows_captions(view) {
        return None;
    }
    let taken = geometry.panel.filter(|_| !window.small()).map_or(0.0, |r| r.w + EDGE);
    let free = window.w - taken;
    let w = (free - 32.0).clamp(0.0, 760.0);
    let mut plate = Dom::create_div().with_id(ids::CAPTIONS).with_css(
        format!(
            "position: absolute; left: {:.0}px; bottom: {BOTTOM:.0}px; width: {w:.0}px; height: {CAPTIONS:.0}px; overflow: hidden; \
             box-sizing: border-box; display: flex; flex-direction: column; justify-content: flex-end; gap: 10px; padding: 12px 18px; border-radius: 16px; background: rgba(12, 13, 15, 0.86);",
            (free - w) / 2.0
        )
        .as_str(),
    );
    let skip = view.call.captions.len().saturating_sub(2);
    for (who, said) in view.call.captions.iter().skip(skip) {
        plate.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: flex-start; gap: 12px; min-width: 0px;")
                .with_child(face(who, 28.0))
                .with_child(
                    Dom::create_div()
                        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
                        .with_child(ui::text(&ui::person_name(who), &format!("font-size: 0.75rem; color: {QUIET};")))
                        .with_child(ui::text(&last_words(said), "font-size: 1rem; line-height: 1.25; color: #ffffff; overflow-wrap: anywhere;")),
                ),
        );
    }
    Some(plate)
}

// ---- the menus ----

/// The menu that is open, over the control it belongs to; a sheet at the bottom of a small window.
#[allow(clippy::too_many_arguments)]
fn menu(
    view: &CallView,
    data: &RefAny,
    actions: &Actions,
    window: &Window,
    popup: Popup,
    controls: &[BarControl],
    places: &[(f32, f32)],
    bar: Rect,
    floats: Option<bool>,
) -> Dom {
    let of = |control: BarControl| controls.iter().position(|c| *c == control).and_then(|i| places.get(i).copied()).unwrap_or((bar.x, bar.w));
    let (content, anchor, w) = match popup {
        Popup::Mic => (mic_menu(view, data, actions), of(BarControl::Mic).0, 320.0),
        Popup::Speaker => (speakers(view, data, actions), of(BarControl::Mic).0, 320.0),
        Popup::Camera => (camera_menu(view, data, actions), of(BarControl::Camera).0, 300.0),
        Popup::Share => {
            let mut rows = vec![menu_title(&t("azmeet-share-which"))];
            for (id, name) in &view.call.displays {
                rows.push(menu_row("desktop_windows", name, None, None, &RefAny::new(About { app: data.clone(), what: *id }), call_ui::on_display));
            }
            (rows, of(BarControl::Share).0, 360.0)
        }
        Popup::React => {
            let (x, own) = of(BarControl::React);
            let w = REACTIONS.len() as f32 * 48.0 + 20.0;
            (vec![reaction_row(data)], x + (own - w) / 2.0, w)
        }
        Popup::More => {
            let (x, own) = of(BarControl::More);
            (more_menu(view, data, actions, window, floats), x + own - 280.0, 280.0)
        }
        Popup::Details => (details(view, data, actions, window), window.left + EDGE - 6.0, 360.0),
    };
    let css = if window.small() {
        format!(
            "position: absolute; left: 0px; bottom: 0px; width: {:.0}px; max-height: {:.0}px; {} border-radius: 22px 22px 0px 0px; padding: \
             10px 0px 18px 0px; -azul-animation-in: azmove-sheet 200ms ease-out;",
            window.w,
            window.h * 0.8,
            parts::MENU_CSS
        )
    } else {
        let x = anchor.min(window.w - w - 8.0).max(8.0);
        let place = if popup == Popup::Details {
            format!("top: {TOP:.0}px;")
        } else {
            format!("bottom: {:.0}px;", window.h - bar.y + 8.0)
        };
        format!(
            "position: absolute; left: {x:.0}px; {place} width: {w:.0}px; max-height: {:.0}px; {} -azul-animation-in: azmove-rise 140ms \
             ease-out;",
            (window.h - TOP - BOTTOM - 16.0).max(0.0),
            parts::MENU_CSS
        )
    };
    let mut plate = Dom::create_div().with_id(ids::MENU).with_css(css.as_str());
    for row in content {
        plate.add_child(row);
    }
    plate
}

/// A list of devices with the one in use ticked.
fn devices(rows: &mut Vec<Dom>, data: &RefAny, icon: &str, title: &str, names: &[String], chosen: usize, device: fn(usize) -> Device) {
    rows.push(menu_title(&t(title)));
    for (i, name) in names.iter().enumerate() {
        let about = RefAny::new(About { app: data.clone(), what: device(i) });
        rows.push(menu_row(icon, name, Some(i == chosen), None, &about, call_ui::on_device));
    }
}

/// What is wrong with a device, and the way to the system's settings.
fn refusal(data: &RefAny, words: &str, open: ButtonOnClickCallbackType) -> Vec<Dom> {
    vec![
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; gap: 12px; padding: 8px 18px; flex-shrink: 0;")
            .with_child(glyph("error", 20, &format!("color: {AMBER};")))
            .with_child(ui::text(&t(words), "font-size: 0.875rem; flex-grow: 1; min-width: 0px;")),
        menu_row("settings", &t("azmeet-open-settings"), None, Some(ids::PERMISSION_SETTINGS), data, open),
        menu_line(),
    ]
}

/// The microphones to choose from, under what is wrong with them.
pub(crate) fn microphones(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<Dom> {
    let mut rows = Vec::new();
    match view.microphone {
        DeviceState::NotAllowed => rows.extend(refusal(data, "azmeet-mic-denied", actions.open_microphone_settings)),
        DeviceState::NoDevice => rows.push(menu_title(&t("azmeet-no-microphone"))),
        DeviceState::Nothing => rows.push(menu_title(&t("azmeet-mic-no-sound"))),
        DeviceState::Off | DeviceState::Starting | DeviceState::Runs => {}
    }
    let s = &view.settings;
    devices(&mut rows, data, "mic", "azmeet-microphone", &s.mics, s.mic_choice, Device::Microphone);
    rows
}

/// The speakers to choose from.
pub(crate) fn speakers(view: &CallView, data: &RefAny, _actions: &Actions) -> Vec<Dom> {
    let mut rows = Vec::new();
    let s = &view.settings;
    devices(&mut rows, data, "volume_up", "azmeet-speaker", &s.speakers, s.speaker_choice, Device::Speaker);
    rows
}

/// The menu of the microphone's arrow: the microphones, the level while it is on, the speakers.
fn mic_menu(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<Dom> {
    let mut rows = microphones(view, data, actions);
    if view.mic && view.microphone != DeviceState::NotAllowed {
        rows.push(Dom::create_div().with_css("padding: 4px 18px 8px 18px; flex-shrink: 0;").with_child(ui::level_meter(view, data)));
    }
    rows.push(menu_line());
    rows.extend(speakers(view, data, actions));
    rows
}

/// The cameras to choose from, and the mirror.
pub(crate) fn camera_menu(view: &CallView, data: &RefAny, actions: &Actions) -> Vec<Dom> {
    let mut rows = Vec::new();
    match view.camera {
        DeviceState::NotAllowed => rows.extend(refusal(data, "azmeet-camera-denied", actions.open_camera_settings)),
        DeviceState::NoDevice | DeviceState::Nothing => rows.push(menu_title(&t("azmeet-camera-no-picture"))),
        DeviceState::Off | DeviceState::Starting | DeviceState::Runs => {}
    }
    let s = &view.settings;
    devices(&mut rows, data, "videocam", "azmeet-camera", &s.cameras, s.camera_choice, Device::Camera);
    rows.push(menu_line());
    rows.push(menu_row("flip", &t("azmeet-mirror"), Some(s.mirror), None, data, call_ui::on_mirror_row));
    rows
}

/// The reactions side by side.
fn reaction_row(data: &RefAny) -> Dom {
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; justify-content: center; padding: 0px 10px; flex-shrink: 0;");
    for (i, reaction) in REACTIONS.iter().enumerate() {
        let about = RefAny::new(About { app: data.clone(), what: i as u8 });
        let name = t(reaction.name);
        let key = azul_appkit::edit_line::plain_key(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-shrink: 1; width: 48px; height: 48px; \
             padding: 0px; margin: 0px; border: none; border-radius: 24px; background: transparent; :hover { background: #44484e; }",
            AzString::from(name.as_str()),
            about,
            call_ui::on_reaction,
            vec![glyph(reaction.icon, 30, &format!("color: {};", reaction.colour))],
        )
        .with_id(AzString::from(format!("{}{i}", ids::REACT_PREFIX).as_str()));
        row.add_child(parts::with_tip(key, &name, true));
    }
    row
}

fn more_menu(view: &CallView, data: &RefAny, actions: &Actions, window: &Window, floats: Option<bool>) -> Vec<Dom> {
    let mut rows = Vec::new();
    if window.small() {
        rows.push(reaction_row(data));
        rows.push(menu_line());
        if ui::can_share_screen() {
            let name = t(if view.screen_on { "azmeet-stop-sharing" } else { "azmeet-share-screen" });
            rows.push(menu_row("present_to_all", &name, Some(view.screen_on), Some(ids::SHARE), data, actions.share));
        }
        let captions = crate::ui_transcribe::button_words(view.transcribe.on);
        rows.push(menu_row("closed_caption", &captions, Some(view.transcribe.on), Some(ids::TRANSCRIBE), data, actions.transcribe));
        rows.push(menu_row("group", &t("azmeet-tab-people"), None, Some(ids::PEOPLE_BUTTON), data, call_ui::on_people_panel));
        rows.push(menu_row("category", &t("azmeet-tools"), None, Some(ids::TOOLS_BUTTON), data, call_ui::on_tools_panel));
        rows.push(menu_line());
    }
    let (icon, name) = if view.speaker_view { ("grid_view", "azmeet-gallery-view") } else { ("view_sidebar", "azmeet-speaker-view") };
    rows.push(menu_row(icon, &t(name), None, Some(ids::VIEW), data, actions.view));
    if let Some(floats) = floats {
        let (icon, name) = if floats { ("grid_view", "azmeet-own-grid") } else { ("picture_in_picture_alt", "azmeet-own-corner") };
        rows.push(menu_row(icon, &t(name), None, Some(ids::OWN), data, call_ui::on_own));
    }
    let (icon, name) = if view.deafened { ("volume_up", "azmeet-undeafen") } else { ("volume_off", "azmeet-deafen") };
    rows.push(menu_row(icon, &t(name), None, Some(ids::DEAFEN), data, actions.deafen));
    if !window.phone {
        let (icon, name) =
            if view.call.fullscreen { ("fullscreen_exit", "azmeet-window") } else { ("fullscreen", "azmeet-fullscreen") };
        rows.push(menu_row(icon, &t(name), None, Some(ids::FULLSCREEN), data, call_ui::on_fullscreen));
    }
    let on = view.recording.own.is_on();
    let name = t(if on { "azmeet-record-stop" } else { "azmeet-record-start" });
    rows.push(menu_row("fiber_manual_record", &name, Some(on), Some(ids::RECORD), data, crate::record_run::on_toggle));
    rows.push(menu_line());
    rows.push(menu_row("query_stats", &t("azmeet-tab-statistics"), None, Some(ids::STATISTICS_BUTTON), data, call_ui::on_statistics_panel));
    rows.push(menu_row("settings", &t("azmeet-settings"), None, Some(ids::SETTINGS_BUTTON), data, call_ui::on_call_settings));
    if view.video_debug {
        rows.push(menu_row("delete", &t("azmeet-drop-packet"), None, Some(ids::DROP), data, actions.drop_packet));
    }
    rows
}

/// The meeting's link with its button, the encryption and the connection.
fn details(view: &CallView, data: &RefAny, actions: &Actions, window: &Window) -> Vec<Dom> {
    let mut rows = vec![ui::text(&t("azmeet-details"), "font-size: 1.0625rem; padding: 8px 18px 6px 18px; flex-shrink: 0;")];
    if !view.link.is_empty() {
        rows.push(
            ui::text(
                &view.link,
                &format!("font-size: 0.8125rem; color: {QUIET}; padding: 0px 18px 6px 18px; overflow-wrap: anywhere; flex-shrink: 0;"),
            )
            .with_id(ids::LINK),
        );
        let name = t(crate::share::link_button_key(view.copied, window.phone));
        let icon = if view.copied { "check" } else if window.phone { "share" } else { "content_copy" };
        rows.push(menu_row(icon, &name, None, Some(ids::COPY_LINK), data, actions.copy_link));
        rows.push(menu_line());
    }
    let fact = |icon: &str, words: &str| {
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; gap: 14px; padding: 6px 18px; flex-shrink: 0;")
            .with_child(glyph(icon, 18, &format!("color: {QUIET}; width: 20px;")))
            .with_child(ui::text(words, "font-size: 0.875rem; flex-grow: 1; min-width: 0px;"))
    };
    if !view.call.words.is_empty() {
        rows.push(fact("verified_user", &t_args("azmeet-direct-words", &[("words", Arg::from(view.call.words.as_str()))])));
    }
    rows.push(fact("lock", &t("azmeet-chat-encrypted")));
    if view.people.len() > 1 {
        rows.push(fact(
            "network_check",
            &t_args("azmeet-status-link-detail", &[("percent", Arg::from(view.link_strength.percent))]),
        ));
    }
    rows
}

#[cfg(test)]
#[path = "ui_call_test.rs"]
mod ui_call_test;
