//! The window shell the document apps share (feature `azul`): AzWriter, AzSheets and AzShow stand in the same window, so what keeps their
//! frame clear of the system and lays their tab strip out is written once, here, and not three times.
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| ^ File | Home | Insert | ...      |      | [^][H][I][..]            |  <- in the status bar's
//! |    +-----------------------------------+      +-+------------------------+     band, round the camera
//! |the | the document, all the room        |      |r| the document           |
//! |side| (no standing Preview)             |      |a|                        |
//! |bar |                                   |      |i|                        |
//! |    +-----------------------------------+      +-+------------------------+
//! |    | status bar                        |      | status bar               |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - [`is_phone`] is the engine's one rule for the phone layout, [`initial_sidebar`] where a window starts (a phone with the drawer shut, a
//!   desktop with the sidebar open), [`follow_form_factor`] puts it back there when the window crosses between the two.
//! - [`for_the_phone`] makes the window draw under the system bars (the tab strip takes the status bar's place); [`status_band`] is that band
//!   now, [`pads`] how far the frame keeps clear of the cutout, the gesture bar and the keyboard on such a window. A desktop window that
//!   sits on a simulated phone does the same once it has hidden the status bar: [`put_on_phone`] switches it at run time,
//!   [`window_draws_under_the_bars`] is what the layout asks.
//! - [`Shell`] is the layout of one frame: the sidebar, the [`Strip`] the ribbon is laid out in and the width left for the document; its
//!   [`Shell::frame`] puts the pieces the app built (ribbon, document, status bar, the phone's sheet) into the family's `AppFrame`.
//!   [`dress_ribbon`] gives the app's `Ribbon` the options every document app sets.
//! - [`clear_of_bars`] keeps a page that is no frame (the settings, the backstage) clear of the bars.

use azul::{
    callbacks::{CallbackInfo, LayoutCallbackInfo},
    css::{LogicalPosition, LogicalSize},
    dom::Dom,
    str::String as AzString,
    svg::LogicalRect,
    widgets::{
        AppFrame, FormFactor, Preview, Ribbon, RibbonButtonFace, Sidebar, SidebarState, StatusBarBand,
        TabLabels, TabsInTitlebar,
    },
    window::{DisplayFeatures, DisplayPreset, SystemBarMode, WindowCreateOptions, WindowFlags},
};

use crate::{frame, insets::Insets, ui};

/// The sidebar's state at the start: a phone starts with the drawer shut (the rail), a desktop with the sidebar open (the open documents
/// are what it is for).
#[must_use]
pub const fn initial_sidebar(phone: bool) -> SidebarState {
    if phone {
        SidebarState::Rail
    } else {
        SidebarState::Expanded
    }
}

/// Settles the sidebar for the layout being built: it is [`initial_sidebar`] at the first layout and again whenever the window crosses between a
/// phone's layout and a desktop's (`seen` is the form the state was decided for, `None` before the first layout). A drawer left open on a
/// desktop must not push a phone's document off its screen, and a window that was widened is a desktop's again, with its sidebar open; inside
/// one form the person's own choice (the toggle) stays. Returns whether the state was decided anew, for whatever else of the app's depends on
/// the form (AzShow's thumbnails).
pub fn follow_form_factor(seen: &mut Option<bool>, sidebar: &mut SidebarState, phone: bool) -> bool {
    if *seen == Some(phone) {
        return false;
    }
    *seen = Some(phone);
    *sidebar = initial_sidebar(phone);
    true
}

/// Whether the layout being built is a phone's: the engine's one rule (a touch platform, or a window simulating a phone, and a window
/// narrower than 600 dp), asked while the DOM is built so that a resize across the width builds it again.
#[must_use]
pub fn is_phone() -> bool {
    FormFactor::Auto.resolved() == FormFactor::Phone
}

/// Whether the window draws under the system bars: on a phone (an Android or iOS build). Elsewhere the engine keeps the root clear of the
/// insets itself, and the app must not do it twice.
#[must_use]
pub const fn draws_under_the_bars() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Whether the window being laid out draws under the system bars NOW. A phone's build always does ([`draws_under_the_bars`]). A window on
/// a host that sits on a simulated phone (`WindowFlags::display_preset`) does once it has hidden the status bar ([`for_the_phone`],
/// [`put_on_phone`]): the engine's simulation reports that bar as not on screen then, as a phone's shell does. Any other window leaves the
/// bars to the engine, and the app must not keep clear of them as well.
#[must_use]
pub fn window_draws_under_the_bars(info: &LayoutCallbackInfo) -> bool {
    draws_under(draws_under_the_bars(), &info.get_display_features())
}

/// [`window_draws_under_the_bars`] for a build (`phone_build`: it runs on a phone) and the display features a window reports.
#[must_use]
pub fn draws_under(phone_build: bool, features: &DisplayFeatures) -> bool {
    phone_build || features.bars.status.into_option().is_some_and(|bar| !bar.visible)
}

/// The flags of a window that draws under the system bars and into the cutout area, and hides the status bar (`on`), or of one that leaves
/// the bars to the engine again.
pub fn phone_flags(flags: &mut WindowFlags, on: bool) {
    flags.extend_into_safe_area = on;
    flags.system_bars.status = if on { SystemBarMode::HiddenTransient } else { SystemBarMode::Visible };
    flags.system_bars.draw_into_cutout = on;
}

/// The window of a phone draws under the system bars and into the cutout area, and hides the status bar (a swipe from the top edge shows
/// it for a moment): the tab strip takes the place of the clock and the battery icons, a document app needs neither while a person works.
/// Everything below the strip keeps clear of the insets itself ([`Shell`]). A window that starts on a simulated phone
/// (`WindowFlags::display_preset`) is a phone's too. Any other window is returned as it is.
#[must_use]
pub fn for_the_phone(mut window: WindowCreateOptions) -> WindowCreateOptions {
    if draws_under_the_bars() || window.window_state.flags.display_preset != DisplayPreset::Off {
        phone_flags(&mut window.window_state.flags, true);
    }
    window
}

/// Puts the running window on `preset`'s phone, or takes it off with `DisplayPreset::Off`: the insets, the cutouts and the bars come from
/// the preset, the status bar is hidden and the window draws under it, so the tab strip stands in its band (what [`for_the_phone`] does
/// at the start). The layout is built again for it: [`window_draws_under_the_bars`] then answers for the new window. On a phone the real
/// bars stay as they are, the preset is the only thing taken off.
pub fn put_on_phone(info: &mut CallbackInfo, preset: DisplayPreset) {
    let mut window = info.get_current_window_state();
    window.flags.display_preset = preset;
    let on = draws_under_the_bars() || preset != DisplayPreset::Off;
    phone_flags(&mut window.flags, on);
    info.modify_window_state(window);
}

/// A WRITING app's window that starts as a phone's (`phone`: the form asked for it, or a touch platform; `form::starts_as_phone`) starts with
/// the ribbon's band folded away, so that the page has the whole window and the tab pills stay on the strip: the band is a quarter of a
/// phone's height (150 dp of 640) and a person who writes needs it only for a moment. The chevron at the left of the strip unfolds it;
/// the choice is the window's (`WindowFlags::tab_content_hidden`), so once a person unfolds or folds it, that holds for the session. Any
/// other window, and any app that keeps its band open as its wireframe shows (a list app), is returned as it is.
#[must_use]
pub fn start_folded(mut window: WindowCreateOptions, phone: bool) -> WindowCreateOptions {
    if folds_at_start(phone) {
        window.window_state.flags.tab_content_hidden = true;
    }
    window
}

/// Whether a writing app's band starts folded: on a phone's window, never on a desktop's.
#[must_use]
pub const fn folds_at_start(phone: bool) -> bool {
    phone
}

/// The status bar's band of the window now (its height and the lanes beside the camera), for a strip that takes the band's place - or
/// `None` while the system still shows its status bar: a shell that does not hide the bar (the window asked for it in [`for_the_phone`])
/// must not have a strip drawn over the clock. `None` on a desktop too (a window made narrow): the strip is an ordinary row at its top.
#[must_use]
pub fn status_band(info: &LayoutCallbackInfo) -> Option<StatusBarBand> {
    let features = info.get_display_features();
    if !draws_under(draws_under_the_bars(), &features) {
        return None;
    }
    if features.bars.status.into_option().is_some_and(|bar| bar.visible) {
        return None;
    }
    Some(StatusBarBand::from_display(
        &features,
        &info.get_safe_area_insets(),
        LogicalSize { width: info.get_window_width(), height: info.get_window_height() },
    ))
}

/// How far the frame keeps from the window's left edge, its right edge and its bottom edge, px. A window the engine insets itself (a
/// desktop, anything that does not draw under the bars) needs only the keyboard's lift; one that draws under the bars (a phone's) keeps
/// clear of the cutout at the sides and rises by the keyboard. Its content runs on under the gesture bar or the home indicator, edge to
/// edge as Android 15 and iOS draw it: a strip of the window's ground kept free under the content was an empty band (the owner's mark).
#[must_use]
pub fn pads(insets: &Insets, draws_under_the_bars: bool) -> (f32, f32, f32) {
    if draws_under_the_bars {
        (insets.left, insets.right, insets.lift())
    } else {
        (0.0, 0.0, insets.inside_root().lift())
    }
}

/// A status band as a box padded by `left` and `right` at its sides sees it. The lanes of a band are in WINDOW coordinates; the strip lays
/// itself out in the box it stands in, which the padding moved. (The cutout lanes already keep clear of the side insets: the padding must
/// not move the strip twice.)
#[must_use]
pub fn band_in_box(band: StatusBarBand, left: f32, right: f32) -> StatusBarBand {
    if left <= 0.0 && right <= 0.0 {
        return band;
    }
    let lanes: Vec<LogicalRect> = band
        .lanes
        .as_slice()
        .iter()
        .map(|lane| LogicalRect {
            origin: LogicalPosition { x: lane.origin.x - left, y: lane.origin.y },
            size: lane.size,
        })
        .collect();
    StatusBarBand {
        lanes: lanes.into(),
        height: band.height,
        width: (band.width - left - right).max(0.0),
    }
}

/// The CSS of the box [`padded`] puts round the frame: the padding, on the ground of the body, so that the strip under the content shows
/// the page and not the window's clear color.
fn padding_css((left, right, bottom): (f32, f32, f32)) -> String {
    format!(
        "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; min-width: 0px; \
         box-sizing: border-box; padding: 0px {right}px {bottom}px {left}px; background: system:window-background;"
    )
}

/// The frame's CSS padding box around it, or none while there is nothing to keep clear of.
fn padded(frame: Dom, pads: (f32, f32, f32)) -> Dom {
    if pads.0 <= 0.0 && pads.1 <= 0.0 && pads.2 <= 0.0 {
        return frame;
    }
    Dom::create_div().with_css(padding_css(pads)).with_child(frame)
}

/// `content` (the settings page, the backstage, AzMail's message window) in a box that keeps clear of the system bars on a window that draws
/// under them, and rises by the keyboard on every window: the keyboard lies over a window that the engine insets itself too. The box is there
/// at no inset as well, so that the content stays the same node, and its text keeps the keyboard, when the keyboard comes.
#[must_use]
pub fn clear_of_bars(content: Dom, info: &LayoutCallbackInfo) -> Dom {
    let insets = page_room(info);
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; \
             box-sizing: border-box; padding: {}px {}px {}px {}px;",
            insets.top,
            insets.right,
            insets.bottom_clear() + insets.lift(),
            insets.left
        ))
        .with_child(content)
}

/// The room of [`clear_of_bars`], for a page whose parts keep clear themselves: each has its ground up to the edge of the window.
#[must_use]
pub fn page_room(info: &LayoutCallbackInfo) -> Insets {
    page_insets(&Insets::of(info), window_draws_under_the_bars(info))
}

/// Where the window begins, seen from the root of its page: left and above it in a window the engine insets itself.
#[must_use]
pub fn window_origin(info: &LayoutCallbackInfo) -> (f32, f32) {
    origin(&Insets::of(info), window_draws_under_the_bars(info))
}

fn origin(insets: &Insets, draws_under_the_bars: bool) -> (f32, f32) {
    if draws_under_the_bars {
        (0.0, 0.0)
    } else {
        (-insets.left, -insets.top)
    }
}

/// What a page that is no frame keeps clear of: the bars and the keyboard, or the keyboard alone in a window the engine insets itself.
fn page_insets(insets: &Insets, draws_under_the_bars: bool) -> Insets {
    if draws_under_the_bars {
        *insets
    } else {
        insets.inside_root()
    }
}

/// The room the tab strip keeps at the window's edges for the OS's window controls the sidebar does not cover, the width it is laid out
/// in, and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    /// Room before the first tab (macOS's traffic lights, as far as the sidebar leaves them).
    pub left: f32,
    /// Room after the last tab (Linux's and Windows's controls over the strip).
    pub right: f32,
    /// The width the ribbon is laid out in, px.
    pub width: f32,
    /// Whether the window is a phone's: the tabs are icon squares, the buttons icons.
    pub phone: bool,
    /// How far the ribbon's content band keeps from the window's left edge: 0, the ribbon spans the window and the phone's rail stands
    /// under its gold line.
    pub content_inset: f32,
    /// The status bar's band the tabs stand in, beside the camera, on a phone that draws under its bars; none elsewhere (the tab row is an
    /// ordinary row then).
    pub band: Option<StatusBarBand>,
}

/// `ribbon` with the options every document app sets: the tab row is the window's title bar (no title row over it), the tabs are icon
/// squares where they name an icon (a phone's) and text elsewhere, a button shows its icon above its words on a desktop and its icon alone on a
/// phone (the words are its name and its tooltip there), the ONE chevron (at the right end of the tab row, the left end on a phone) folds the band
/// away, and the strip takes the status bar's band where it has one.
#[must_use]
pub fn dress_ribbon(ribbon: Ribbon, strip: &Strip) -> Ribbon {
    let platform = ui::tabs_in_titlebar();
    let dressed = ribbon
        .with_tabs_in_titlebar(TabsInTitlebar::create(platform.top, strip.left.max(0.0), strip.right.max(platform.right)))
        .with_labels(TabLabels::Auto)
        .with_button_face(if strip.phone { RibbonButtonFace::Icon } else { RibbonButtonFace::Both })
        .with_content_inset(strip.content_inset)
        .with_content_toggle(true)
        .with_available_width(strip.width);
    match strip.band.clone() {
        Some(band) => dressed.with_status_bar(band),
        None => dressed,
    }
}

/// [`dress_ribbon`] for an app whose commands no icon tells apart (five orders of a list, a card and a list to print): a phone's buttons
/// are words. A desktop shows both as ever.
#[must_use]
pub fn dress_ribbon_in_words(ribbon: Ribbon, strip: &Strip) -> Ribbon {
    let dressed = dress_ribbon(ribbon, strip);
    if strip.phone { dressed.with_button_face(RibbonButtonFace::Text) } else { dressed }
}

/// The most buttons a phone's pane has beside its title.
const BUTTONS_BESIDE_A_TITLE: usize = 3;

/// `preview` with `title` over it. With more than three buttons beside it a phone would cut the title to a letter or two: it is not
/// drawn then, and a screen reader still says it. `buttons` are the ones of the header: the details and what stands at its end.
#[must_use]
pub fn titled_pane(preview: Preview, title: &str, buttons: usize, phone: bool) -> Preview {
    let shown = if phone && buttons > BUTTONS_BESIDE_A_TITLE { "" } else { title };
    preview.with_title(shown).with_accessibility_name(title)
}

/// The layout of one frame: what the app's pieces (the ribbon, the document) are built against, and the frame they go into.
pub struct Shell {
    /// The strip the ribbon is laid out in.
    pub strip: Strip,
    /// The width left for the document beside the sidebar, px.
    pub main_width: f32,
    /// How far the frame keeps from the left, the right and the bottom of the window ([`pads`]).
    pub pad: (f32, f32, f32),
    sidebar: Sidebar,
    phone: bool,
}

impl Shell {
    /// The layout of the window now around `sidebar` (the app's, with the window's width: `frame::sidebar_in_window`).
    #[must_use]
    pub fn new(info: &LayoutCallbackInfo, sidebar: Sidebar, phone: bool) -> Self {
        let width = info.get_window_width();
        let title = ui::title_insets(info);
        let pad = pads(&Insets::of(info), window_draws_under_the_bars(info));
        let band = status_band(info).map(|band| band_in_box(band, pad.0, pad.1));
        let main_width = (width - pad.0 - pad.1 - sidebar.column().in_frame(width)).max(1.0);
        let strip = Strip {
            left: frame::tab_row_left_pad(&sidebar),
            right: title.right,
            // the ribbon spans the window: the phone's rail stands under it
            width: main_width + sidebar.phone_content_inset(),
            phone,
            content_inset: 0.0,
            band,
        };
        Self { strip, main_width, pad, sidebar, phone }
    }

    /// The family's `AppFrame` around the pieces: the sidebar, `header` (the ribbon), `body` (the document), `footer` (the status bar),
    /// the `preview` pane when the app has one open (opt-in: the document apps open it on demand) and the phone's `sheet` over it all,
    /// padded by what the window keeps clear of. The frame carries `dom_id`.
    #[must_use]
    pub fn frame(
        self,
        header: Dom,
        body: Dom,
        footer: Dom,
        preview: Option<Preview>,
        sheet: Option<Dom>,
        dom_id: AzString,
    ) -> Dom {
        let mut frame = AppFrame::create(header, body)
            .with_sidebar(self.sidebar)
            .with_footer(footer)
            .with_dom_id(dom_id)
            .with_form(if self.phone { FormFactor::Phone } else { FormFactor::Desktop });
        if let Some(preview) = preview {
            frame = frame.with_preview(preview);
        }
        if let Some(sheet) = sheet {
            frame = frame.with_sheet(sheet);
        }
        padded(frame.dom(), self.pad)
    }
}

#[cfg(test)]
#[path = "shell_test.rs"]
mod shell_test;
