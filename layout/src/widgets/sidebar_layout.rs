//! The numbers of the sidebar family: how wide the left sidebar is in each of its states, how a
//! phone's drawer pushes the main view aside, how far the Preview may be dragged, where its
//! pane stops - plain functions of plain numbers, so every rule is tested without a window
//! (`sidebar_layout_test.rs`). The DOM of the widgets (`sidebar.rs`, `preview.rs`,
//! `app_frame.rs`) only reads the answers.
//!
//! # The two form factors
//!
//! A DESKTOP has a left [`crate::widgets::sidebar::Sidebar`] (full height, an icon rail when it is
//! collapsed, a wide column when it is expanded) and a Preview docked at the RIGHT below the
//! tab ribbon. A PHONE has the same sidebar in two shapes and no strip of icons at its side:
//! closed it is a BAR at the foot of the window (icons over words, [`ClosedSidebar`]), expanded it
//! is a drawer that PUSHES the whole main view to the side, tab pills included, and never lies
//! over it. The Preview is docked at the BOTTOM there, as a pane whose height is dragged.
//! Nothing has a bottom pane on a desktop and nothing has a right sidebar on a phone: two side
//! bars on a narrow screen only confuse. The Preview is the app's choice: an app that adds none
//! has no dock, no grip and no bottom pane.
//!
//! # The rail
//!
//! Collapsed, the sidebar is a strip [`RAIL_WIDTH`] (18 px) wide on a desktop - "a compromise,
//! neither too big nor too hard to hit" - with icons of [`RAIL_ICON_PX`] (13 px). A tablet has the
//! desktop's layout under a finger: its strip is [`RAIL_WIDTH_TOUCH`] (48 pt) wide. What a finger or a pointer
//! may hit is wider than what is drawn: every button of the rail reaches [`RAIL_SLOP`] (18 px)
//! inward over the main view, invisibly, and a swipe inward from the rail expands the sidebar
//! ([`EDGE_SWIPE_PX`]). The rail holds two groups: NAVIGATION icons at the top and the app's
//! QUICK ACCESS buttons at the bottom, above the status slot and the toggle.
//!
//! # The bar of a phone
//!
//! A phone never shows the strip. Its closed sidebar is a bar at the foot of the window, where both thumbs
//! reach: the button that opens the drawer, then [`BAR_SLOTS`] slots for the first pages and the last tools
//! ([`bar_split`]), each an icon over a word and at least [`BAR_SLOT_MIN`] wide. What the bar has no slot for
//! stands in the drawer. A phone held sideways has little height: its bar is lower, with the word beside the
//! icon ([`ClosedSidebar::LowBar`]). A swipe inward from the window's edge opens the drawer
//! ([`EDGE_PRESS_PX`]).
//!
//! # The phone's proportions
//!
//! The wireframe draws a phone 252 px wide, a Pixel 8 is 412 pt wide: every size of the drawing
//! is [`PHONE_SCALE`] times smaller than the phone it stands for. A phone's chrome takes the
//! drawing's RELATIVE sizes, so a pixel number of the drawing is multiplied by [`PHONE_SCALE`].
//! The touch floor does not move: a slot of the bar and a button stay 48 pt tall, the height the
//! drawing's rows already come to when they are scaled.
//!
//! # The OS's window controls
//!
//! No desktop layout has a title bar. The window controls (macOS's traffic lights) are drawn by
//! the OS over the top-left corner of the window, which is the top of the left sidebar: the
//! sidebar keeps a band of [`controls_height`] there. They are wider than the 18 px rail and
//! overhang it: the tab row starts after them ([`header_left_pad`]). A layout without a sidebar
//! leaves the room before its first tab in the same way.

use azul_css::system::Handedness;

use crate::widgets::{
    detents::{Heights, SheetDetent},
    tabs::{compact_height_build, phone_build},
};

/// Which form factor a widget of the sidebar family is built for.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum FormFactor {
    /// Automatically selects `Phone` on touch platforms when the window is narrower than
    /// `PHONE_MAX_WIDTH` (600 px), and `Desktop` otherwise; re-evaluated across resizes via size queries.
    #[default]
    Auto,
    /// A desktop whatever the platform and the window say: a left sidebar and a right Preview.
    Desktop,
    /// A phone whatever the platform and the window say: a left sidebar with a drawer and a
    /// bottom pane. What a desktop window shows to try the phone's layout (`AzWidgets`), and what
    /// a test builds.
    Phone,
}

impl FormFactor {
    /// Whether this is the phone's layout, `Auto` answered by the window being built.
    #[must_use]
    pub fn is_phone(self) -> bool {
        match self {
            Self::Auto => phone_build(),
            Self::Desktop => false,
            Self::Phone => true,
        }
    }

    /// This form factor with `Auto` answered: `Desktop` or `Phone`.
    #[must_use]
    pub fn resolved(self) -> Self {
        if self.is_phone() {
            Self::Phone
        } else {
            Self::Desktop
        }
    }
}

/// How much of its width the left sidebar shows.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarState {
    /// Full sidebar showing section titles, row labels and counts, and status rows (rendered as
    /// a drawer on phone form factors).
    Expanded,
    /// The closed sidebar, the default: on a desktop an icon rail 18 px wide with the navigation icons at the
    /// top, the quick-access buttons at the bottom, the status slot and the toggle; on a phone the bar at the
    /// foot of the window.
    #[default]
    Rail,
    /// A strip of 16 px at the window's edge with a grab handle in it (a phone shows its bar instead). Supported by the code and
    /// never part of the toggle's round unless the sidebar asks for it
    /// (`with_handle_in_cycle`).
    Handle,
}

impl SidebarState {
    /// Returns the next `SidebarState` when toggling (alternates between `Expanded` and `Rail`,
    /// or cycles `Expanded` -> `Rail` -> `Handle` -> `Expanded` when `handle` is `true`, opening `Handle` to `Rail` first).
    #[must_use]
    pub const fn toggled(self, handle: bool) -> Self {
        match (self, handle) {
            (Self::Expanded, _) => Self::Rail,
            (Self::Rail, false) => Self::Expanded,
            (Self::Rail, true) => Self::Handle,
            (Self::Handle, false) => Self::Rail,
            (Self::Handle, true) => Self::Expanded,
        }
    }

    /// Where a click on the handle strip leads: the rail.
    #[must_use]
    pub const fn from_handle(self) -> Self {
        match self {
            Self::Handle => Self::Rail,
            other => other,
        }
    }
}

// ---- the edges: which side of the window a part stands at ----

/// An edge of the window.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Edge {
    /// The left edge.
    Left,
    /// The right edge.
    Right,
}

impl Edge {
    /// The border of a part at this edge that faces the content beside it (`border-right` of a
    /// part at the left edge).
    #[must_use]
    pub const fn inner_border(self) -> &'static str {
        match self {
            Self::Left => "border-right",
            Self::Right => "border-left",
        }
    }

    /// The offset property that places something against this edge of its box (`left`).
    #[must_use]
    pub const fn offset(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    /// The margin property on the side of a part at this edge that faces the window's edge (the
    /// 1 px a button keeps from it).
    #[must_use]
    pub const fn margin_outer(self) -> &'static str {
        match self {
            Self::Left => "margin-left",
            Self::Right => "margin-right",
        }
    }

    /// The offset property that places something against the side of a box that faces AWAY from
    /// this edge (`left` of a pane that is docked at the right edge: its border with the body).
    #[must_use]
    pub const fn inward_offset(self) -> &'static str {
        match self {
            Self::Left => "right",
            Self::Right => "left",
        }
    }

    /// The `align-items` value that puts a column's children against this edge.
    #[must_use]
    pub const fn align_start(self) -> &'static str {
        match self {
            Self::Left => "flex-start",
            Self::Right => "flex-end",
        }
    }

    /// +1.0 where "inward" (away from this edge) is toward larger x, -1.0 where it is toward smaller x:
    /// the sign of a swipe that opens the drawer.
    #[must_use]
    pub const fn inward(self) -> f32 {
        match self {
            Self::Left => 1.0,
            Self::Right => -1.0,
        }
    }
}

/// The hand the family is built for: right-handed users only, for now. EVERYTHING mirrors for a
/// left-handed user later (the sidebar's side, the rail, the sheet's grips, the Preview's dock,
/// the chevron, the close buttons); the mirror is not built, and each left / right decision of a
/// widget is made in ONE place: [`sidebar_edge`] and [`preview_edge`], which read [`Handedness`].
pub const BUILT_FOR: Handedness = Handedness::RightHanded;

/// The edge the sidebar (its rail, its quick access, its drawer) stands at: the left for a
/// right-handed user, whose thumb sweeps the lower left of a phone held upright.
#[must_use]
pub const fn sidebar_edge(hand: Handedness) -> Edge {
    match hand {
        Handedness::RightHanded => Edge::Left,
        Handedness::LeftHanded => Edge::Right,
    }
}

/// The edge the Preview's right dock stands at: the right for a right-handed user.
#[must_use]
pub const fn preview_edge(hand: Handedness) -> Edge {
    match hand {
        Handedness::RightHanded => Edge::Right,
        Handedness::LeftHanded => Edge::Left,
    }
}

// ---- the left sidebar ----

/// How many times a phone is larger than the wireframe's drawing of it: the drawing is 252 px
/// wide, a Pixel 8 412 pt (the one preset of the pictures, host, devices and site: 412 x 915).
pub const PHONE_SCALE: f32 = 412.0 / 252.0;
/// The icon rail's width on a desktop, in logical px, the smallest width a strip of icons has: "a compromise,
/// neither too big nor too hard to hit" (the user: the hit slop and the edge swipe make up for it).
pub const RAIL_WIDTH: f32 = 18.0;
/// The size of the icons in the rail on a desktop, px (12 to 14 in the wireframe).
pub const RAIL_ICON_PX: f32 = 13.0;
/// The icon rail's width on a tablet, pt: a finger's slot (48 dp), so that the icons have room around them.
pub const RAIL_WIDTH_TOUCH: f32 = 48.0;
/// The size of the icons in the rail on a tablet, pt.
pub const RAIL_ICON_PX_TOUCH: f32 = 22.0;

/// The rail's width: [`RAIL_WIDTH_TOUCH`] under a finger, [`RAIL_WIDTH`] elsewhere.
#[must_use]
pub const fn rail_width(touch: bool) -> f32 {
    if touch {
        RAIL_WIDTH_TOUCH
    } else {
        RAIL_WIDTH
    }
}

/// The size of the rail's icons: [`RAIL_ICON_PX_TOUCH`] under a finger, [`RAIL_ICON_PX`] elsewhere.
#[must_use]
pub const fn rail_icon_px(touch: bool) -> f32 {
    if touch {
        RAIL_ICON_PX_TOUCH
    } else {
        RAIL_ICON_PX
    }
}

/// The size of a status indicator in the rail: [`RAIL_STATUS_PX_TOUCH`] under a finger,
/// [`RAIL_STATUS_PX`] elsewhere.
#[must_use]
pub const fn rail_status_px(touch: bool) -> f32 {
    if touch {
        RAIL_STATUS_PX_TOUCH
    } else {
        RAIL_STATUS_PX
    }
}

// ---- the bar of a phone ----

/// Where a closed sidebar stands, and in which shape.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ClosedSidebar {
    /// A strip of icons (or the grab handle) at the window's edge, beside the main view: a desktop and a tablet.
    Strip,
    /// A bar at the foot of the window, each icon over its word: a phone.
    Bar,
    /// The same bar, lower, each word beside its icon: a phone held sideways, which is wide and has little height.
    LowBar,
}

impl ClosedSidebar {
    /// The shape of the closed sidebar in the window being built, for the form factor the app named. A phone held
    /// sideways is wider than a phone's layout and gets the desktop's forms, but not the desktop's strip of icons.
    #[must_use]
    pub fn of(form: FormFactor) -> Self {
        // both are asked every time, so that a resize across either builds the window again
        Self::for_window(form.is_phone(), compact_height_build())
    }

    /// The shape in a window with the phone's layout (`phone`), or in a touch window of compact height (`short`).
    #[must_use]
    pub const fn for_window(phone: bool, short: bool) -> Self {
        match (phone, short) {
            (true, _) => Self::Bar,
            (false, true) => Self::LowBar,
            (false, false) => Self::Strip,
        }
    }

    /// Whether the closed sidebar is a bar at the foot of the window: it takes nothing of the main view's width.
    #[must_use]
    pub const fn is_bar(self) -> bool {
        match self {
            Self::Strip => false,
            Self::Bar | Self::LowBar => true,
        }
    }

    /// The least height of the bar, pt; 0 for the strip.
    #[must_use]
    pub const fn bar_height(self) -> f32 {
        match self {
            Self::Strip => 0.0,
            Self::Bar => BAR_HEIGHT,
            Self::LowBar => BAR_HEIGHT_LOW,
        }
    }
}

/// The least height of a phone's bar, pt: an icon over a word. It grows with the text up to [`CHROME_TEXT_SCALE_MAX`].
pub const BAR_HEIGHT: f32 = 56.0;
/// The least height of the bar of a phone held sideways, pt: a finger's slot.
pub const BAR_HEIGHT_LOW: f32 = 48.0;
/// How many slots the bar has beside the button that opens the drawer.
pub const BAR_SLOTS: usize = 4;
/// The narrowest and the widest a slot of the bar is, pt: five of the narrowest fit a phone 320 wide.
pub const BAR_SLOT_MIN: f32 = 48.0;
pub const BAR_SLOT_MAX: f32 = 168.0;
/// The size of an icon of the bar, pt.
pub const BAR_ICON_PX: f32 = 22.0;
/// The size of a word of the bar, pt.
pub const BAR_WORD_PX: f32 = 12.0;
/// How near to the window's edge a press must be for a swipe inward to open the drawer, pt.
pub const EDGE_PRESS_PX: f32 = 20.0;

/// How the slots of the bar are shared.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct BarSplit {
    /// How many of the app's pages (the rail's buttons) the bar shows.
    pub pages: usize,
    /// How many of the app's tools it shows.
    pub tools: usize,
}

/// How the [`BAR_SLOTS`] slots are shared between `pages` pages and `tools` tools: half for each kind when there are enough of both, and
/// what one kind leaves free is the other's.
#[must_use]
pub const fn bar_split(pages: usize, tools: usize) -> BarSplit {
    let half = BAR_SLOTS / 2;
    let left_by_pages = BAR_SLOTS - if pages < half { pages } else { half };
    let tools = if tools < left_by_pages { tools } else { left_by_pages };
    let left_by_tools = BAR_SLOTS - tools;
    BarSplit {
        pages: if pages < left_by_tools { pages } else { left_by_tools },
        tools,
    }
}

/// Which of the app's pages stand in the `room` slots of the bar, by their place in the list: the first ones, and the open page (`open`)
/// in the last slot when it is none of them, so that the bar always says where one is.
#[must_use]
pub fn bar_pages(count: usize, open: Option<usize>, room: usize) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..count.min(room)).collect();
    if let (Some(open), Some(last)) = (open.filter(|at| *at < count && *at >= room), shown.last_mut()) {
        *last = open;
    }
    shown
}

/// Whether a press at `x` in a window `width` wide is near enough to `edge` to begin the swipe that opens the drawer.
#[must_use]
pub fn press_at_edge(edge: Edge, x: f32, width: f32) -> bool {
    let from_edge = match edge {
        Edge::Left => x,
        Edge::Right => width - x,
    };
    from_edge.is_finite() && (0.0..=EDGE_PRESS_PX).contains(&from_edge)
}

/// The most the user's text size (the system's accessibility setting) may grow the TEXT of the family's chrome:
/// the glyphs and digits of the collapsed rail (an 18 px column of 16 px faces), the icons and words of a phone's bar, the bottom pane's bar (a 48 px
/// detent) and the location block of the tab band (106 px). Their boxes are fixed px, a glyph at three times its
/// size would break them. Everything else of the family (the rows, the headers, the right dock, the sheet) grows
/// with the text without a cap. A cap below 1.0 reads as 1.0 (it limits growth only).
pub const CHROME_TEXT_SCALE_MAX: f32 = 1.3;
// a cap below 1.0 reads as 1.0 in the engine: it would cap nothing more, so the number is held to 1.0 and above
const _: () = assert!(CHROME_TEXT_SCALE_MAX >= 1.0);

/// The declaration of [`CHROME_TEXT_SCALE_MAX`] for the CSS of the ROOT of a chrome subtree: the custom property
/// `--azul-text-scale-max` inherits, and the engine caps the scale of every font size, absolute line height and
/// spacing under the node at it (one per subtree, written where the subtree's root is built).
#[must_use]
pub fn chrome_text_cap() -> String {
    format!("--azul-text-scale-max: {CHROME_TEXT_SCALE_MAX};")
}

/// Whether a node's own style declares the property `ty` unconditionally (what the tests of the widgets ask).
#[cfg(test)]
pub(crate) fn declares(style: &azul_css::css::Css, ty: azul_css::props::property::CssPropertyType) -> bool {
    style.iter_inline_properties().any(|(p, conditions)| p.get_type() == ty && conditions.as_ref().is_empty())
}

/// Whether a node's own style declares the chrome cap (what the tests of the widgets that set it ask).
#[cfg(test)]
pub(crate) fn declares_chrome_cap(style: &azul_css::css::Css) -> bool {
    use azul_css::css::CssDeclaration;
    style.rules.as_ref().iter().any(|rule| {
        rule.declarations.as_ref().iter().any(|d| {
            matches!(d, CssDeclaration::CustomProperty(c)
                if c.name.as_str() == "azul-text-scale-max" && c.value.as_str() == "1.3")
        })
    })
}
/// How far every button of the rail reaches inward over the main view, invisibly, px (16 to 20
/// in the wireframe): what is hit is wider than what is drawn.
pub const RAIL_SLOP: f32 = 18.0;
/// How far a drag that starts on the rail must go inward before it opens the drawer, px.
pub const EDGE_SWIPE_PX: f32 = 24.0;
/// Whether the platform is touch-first (Android, iOS): its rows, slots and buttons are finger-sized
/// whatever the form factor says (a tablet at 600 dp and more is the desktop's layout with fingers on it).
pub const TOUCH_PLATFORM: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// How far above a bottom pane's grip bar a press still grabs it, px: 2 for a pointer, a finger
/// gets more room (the bar is 48 px tall, a finger's pad).
#[must_use]
pub const fn grip_reach_above(touch: bool) -> f32 {
    if touch {
        14.0
    } else {
        2.0
    }
}

/// The most quick-access buttons the rail shows: the rest is dropped with a diagnostic.
pub const MAX_QUICK_ACTIONS: usize = 12;
/// The most tools the expanded sidebar draws in its tools zone. The rest is dropped with a diagnostic.
pub const MAX_TOOLS: usize = 48;
/// The most of the sidebar's height the tools zone takes. A longer zone scrolls inside itself.
pub const TOOLS_MAX_SHARE: f32 = 0.5;
/// A tool button of the expanded sidebar: 28 px with a pointer, 44 pt under a finger.
/// A drawer of 313 pt holds six of the large ones in a row.
pub const TOOL_BUTTON_DESKTOP: f32 = 28.0;
pub const TOOL_BUTTON_PHONE: f32 = 44.0;
/// The glyph in a tool button: 16 px with a pointer, 24 pt under a finger.
pub const TOOL_GLYPH_DESKTOP: f32 = 16.0;
pub const TOOL_GLYPH_PHONE: f32 = 24.0;
/// The handle's width, on both.
pub const HANDLE_WIDTH: f32 = 16.0;
/// The expanded sidebar's width on a desktop when the app asks for none.
pub const EXPANDED_WIDTH_DEFAULT: f32 = 240.0;
/// [`EXPANDED_WIDTH_DEFAULT`] in `rem` (16 px at the default text size): the width the app did not choose grows with the system's
/// text size, so that the names do not truncate at twice the size.
pub const EXPANDED_WIDTH_DEFAULT_REM: f32 = EXPANDED_WIDTH_DEFAULT / 16.0;
/// The most of its frame (percent) a sidebar of the default width takes at a large text size: the page keeps its room.
pub const EXPANDED_WIDTH_MAX_PERCENT: f32 = 45.0;
/// The narrowest and the widest an expanded desktop sidebar is made.
pub const EXPANDED_WIDTH_MIN: f32 = 160.0;
pub const EXPANDED_WIDTH_MAX: f32 = 420.0;
/// The drawer's width on a phone: this share of the frame (percent) up to [`DRAWER_MAX_WIDTH`].
pub const DRAWER_PERCENT: f32 = 76.0;
/// The widest a phone's drawer is, logical px: a phone held wide or a large window with the phone
/// layout does not get a sheet as wide as itself.
pub const DRAWER_MAX_WIDTH: f32 = 360.0;
/// A row of the expanded sidebar: 28 px with a pointer, 44 pt under a finger (iOS's touch target; the
/// owner asked for denser rows than Android's 48 dp, 2026-12-05).
pub const ROW_HEIGHT_DESKTOP: f32 = 28.0;
pub const ROW_HEIGHT_PHONE: f32 = 44.0;
/// The height of a button's slot in the rail: 30 px with a pointer, 48 pt under a finger (the slot is
/// the rail's width + [`RAIL_SLOP`] wide, the drawn button the rail's width less 2).
pub const RAIL_BUTTON_DESKTOP: f32 = 30.0;
pub const RAIL_BUTTON_TOUCH: f32 = 48.0;
/// How far a nested row steps in, per level, in px.
pub const INDENT_PER_DEPTH: f32 = 16.0;
/// The deepest nesting the sidebar draws: a tree deeper than this is drawn at this depth (and a
/// diagnostic says so once).
pub const MAX_DEPTH: usize = 12;
/// The most rows a sidebar builds: the rest of a longer list is dropped with a diagnostic.
pub const MAX_ROWS: usize = 5_000;
/// The most status indicators the foot of the sidebar shows.
pub const MAX_STATUSES: usize = 6;
/// The status pie's disc in the expanded sidebar, in logical px: larger than the pie marker's
/// 11 px so the glance reads at arm's length.
pub const STATUS_PIE_PX: f32 = 18.0;
/// The status indicator's size in the rail on a desktop, px: the icons' size.
pub const RAIL_STATUS_PX: f32 = 13.0;
/// The status indicator's size in the rail on a tablet, pt: the wireframe's 11 px pie at [`PHONE_SCALE`].
pub const RAIL_STATUS_PX_TOUCH: f32 = 18.0;

/// A wanted expanded width held to its limits; no number is the default.
#[must_use]
pub fn clamp_expanded_width(wanted: f32) -> f32 {
    if !wanted.is_finite() || wanted <= 0.0 {
        return EXPANDED_WIDTH_DEFAULT;
    }
    wanted.clamp(EXPANDED_WIDTH_MIN, EXPANDED_WIDTH_MAX)
}

/// How wide the left sidebar's column is.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarColumnWidth {
    /// A width in px, or 0 where the column is a share of the frame.
    pub px: f32,
    /// A share of the frame in percent (the phone's drawer), or 0 where the width is in px.
    pub percent: f32,
    /// The most the percent share may come to, px; 0 for no cap.
    pub max_px: f32,
}

impl SidebarColumnWidth {
    const fn px(px: f32) -> Self {
        Self {
            px,
            percent: 0.0,
            max_px: 0.0,
        }
    }

    /// The column's width in a frame `frame_w` wide (a share and its cap resolved).
    #[must_use]
    pub fn in_frame(self, frame_w: f32) -> f32 {
        if self.percent > 0.0 {
            let share = frame_w.max(0.0) * self.percent / 100.0;
            if self.max_px > 0.0 {
                share.min(self.max_px)
            } else {
                share
            }
        } else {
            self.px
        }
    }
}

/// The width of the left sidebar's column: the rail's ([`rail_width`]: narrower than the OS's
/// window controls on a desktop, they overhang it), the handle's or the expanded one's (a phone's
/// drawer is a share of the frame). A phone's closed sidebar is a bar at the foot: no column at all.
#[must_use]
pub fn column_width(
    state: SidebarState,
    form: FormFactor,
    expanded: f32,
    controls_left: f32,
) -> SidebarColumnWidth {
    match state {
        SidebarState::Handle | SidebarState::Rail if ClosedSidebar::of(form).is_bar() => SidebarColumnWidth::px(0.0),
        SidebarState::Handle => SidebarColumnWidth::px(HANDLE_WIDTH),
        SidebarState::Rail => SidebarColumnWidth::px(rail_width(TOUCH_PLATFORM)),
        SidebarState::Expanded if form.is_phone() => SidebarColumnWidth {
            px: 0.0,
            percent: DRAWER_PERCENT,
            max_px: DRAWER_MAX_WIDTH,
        },
        SidebarState::Expanded => {
            let wanted = clamp_expanded_width(expanded);
            // never narrower than the window controls, which also sit over it
            let controls = if controls_left.is_finite() { controls_left.max(0.0) } else { 0.0 };
            SidebarColumnWidth::px(wanted.max(controls))
        }
    }
}

/// Whether the main view is PUSHED by the sidebar (it keeps the width of the frame and slides
/// out of the window's right edge) instead of shrinking beside it: a phone's open drawer.
#[must_use]
pub fn pushes_main(state: SidebarState, form: FormFactor) -> bool {
    state == SidebarState::Expanded && form.is_phone()
}

/// The height of the band at the top of the left sidebar that the OS's window controls sit
/// in: the title bar's height on a platform whose controls are at the left (`controls_left`
/// above 0), else nothing.
#[must_use]
pub fn controls_height(controls_left: f32, title_height: f32) -> f32 {
    if controls_left.is_finite() && controls_left > 0.0 && title_height.is_finite() {
        title_height.max(0.0)
    } else {
        0.0
    }
}

/// Whether a drag of (`dx`, `dy`) px from a press on the rail is the swipe that opens the
/// drawer: inward by [`EDGE_SWIPE_PX`] or more, and mostly horizontal (at least twice as far
/// along as across), so that scrolling the rail's buttons does not open it.
#[must_use]
pub fn swipe_opens(dx: f32, dy: f32) -> bool {
    dx.is_finite() && dy.is_finite() && dx >= EDGE_SWIPE_PX && dx > 2.0 * dy.abs()
}

/// [`swipe_opens`] for the sidebar standing at `edge`: `dx` is the drag's x in window coordinates,
/// which is inward where `edge.inward()` says.
#[must_use]
pub fn swipe_opens_at(edge: Edge, dx: f32, dy: f32) -> bool {
    swipe_opens(dx * edge.inward(), dy)
}

/// How far the tab row keeps from the window's left edge to clear the window controls the sidebar
/// does not cover: the controls' width less the sidebar column's (a layout without a sidebar
/// passes 0 for the column).
#[must_use]
pub fn header_left_pad(controls_left: f32, column_px: f32) -> f32 {
    let controls = if controls_left.is_finite() { controls_left.max(0.0) } else { 0.0 };
    let column = if column_px.is_finite() { column_px.max(0.0) } else { 0.0 };
    (controls - column).max(0.0)
}

// ---- the Preview ----

/// Where the Preview is docked.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum PreviewDock {
    /// A desktop's right side, below the tab ribbon, dragged by its left border (its width); a
    /// phone's bottom pane (its height, dragged by its grip).
    #[default]
    Auto,
    /// The right side, whatever the form factor.
    Right,
    /// The bottom, whatever the form factor.
    Bottom,
}

impl PreviewDock {
    /// The dock in `form`: `Auto` is the right on a desktop and the bottom on a phone.
    #[must_use]
    pub fn resolved(self, form: FormFactor) -> Self {
        match self {
            Self::Auto if form.is_phone() => Self::Bottom,
            Self::Auto => Self::Right,
            other => other,
        }
    }
}

/// The right-docked Preview's width when the app asks for none, in px.
pub const PREVIEW_WIDTH_DEFAULT: f32 = 320.0;
/// The narrowest a Preview is dragged to (right dock), px.
pub const PREVIEW_WIDTH_MIN: f32 = 200.0;
/// The widest, as a share of the container beside it.
pub const PREVIEW_WIDTH_MAX_SHARE: f32 = 0.60;
/// What the content beside a right-docked Preview keeps, px.
pub const BODY_MIN_WIDTH: f32 = 240.0;
/// The grip's row: a finger-sized strip with the handle in the middle, and in a bottom pane the
/// title at its left and the (?) buttons at its right, px. A bottom pane exists on a phone.
pub const GRIP_HEIGHT: f32 = 48.0;
/// The bottom pane has FOUR detents (wireframe v19, rule 11): the COLLAPSED bar, the PEEK, the
/// HALF and the FULL height, with a smooth drag between them. The collapsed bar is the grip row
/// with the title in it, a finger's 48: the wireframe's 30 px bar at the phone's scale (49). The
/// pane is never closed by a drag, only by the app, and a bar this small is what an app that is
/// being typed into (Writer, Notes) wants.
pub const PANE_COLLAPSED: f32 = 48.0;
/// The peek, px: enough of the item to see what it is. The wireframe's 130 px at the phone's
/// scale (212).
pub const PANE_PEEK: f32 = 212.0;
/// The half detent, as a share of the container above the footer.
pub const PANE_HALF_SHARE: f32 = 0.50;
/// The full detent, as a share of the container above the footer.
pub const PANE_MAX_SHARE: f32 = 0.85;
/// The bottom pane's height when the app asks for none, px: the peek.
pub const PANE_HEIGHT_DEFAULT: f32 = PANE_PEEK;
/// A pane released this close to a detent settles ON it, px; between the detents it stays where it
/// was left (a drag is smooth, the detents are only magnetic).
pub const PANE_SNAP: f32 = 28.0;
/// The finger's travel before a press on the grip becomes a drag, px.
pub const GRIP_SLOP: f32 = 4.0;
/// The border of the right dock that is grabbed: this wide, centred on the border, px (a
/// pointer; a finger gets the grip's height).
pub const BORDER_GRAB: f32 = 10.0;

/// A Preview width held between its minimum and what the container spares: at most
/// [`PREVIEW_WIDTH_MAX_SHARE`] of it and never so much that the body beside it is narrower
/// than [`BODY_MIN_WIDTH`]; no number (and 0, "the app said nothing") is the default; a negative
/// width is the minimum. The minimum wins over the maximum in a container too narrow for both.
/// A container that is not known (no number) puts no upper limit.
#[must_use]
pub fn clamp_preview_width(wanted: f32, container_w: f32) -> f32 {
    let wanted = if !wanted.is_finite() || wanted == 0.0 { PREVIEW_WIDTH_DEFAULT } else { wanted };
    let container = if container_w.is_finite() { container_w.max(0.0) } else { 0.0 };
    if container <= 0.0 {
        return wanted.max(PREVIEW_WIDTH_MIN);
    }
    let max = (container * PREVIEW_WIDTH_MAX_SHARE)
        .min(container - BODY_MIN_WIDTH)
        .max(PREVIEW_WIDTH_MIN);
    wanted.clamp(PREVIEW_WIDTH_MIN, max)
}

/// The four detents of the bottom pane in a container `container_h` tall: the rules are the shared ones of
/// `detents.rs` (the `BottomSheet`'s, WP-E2), the wireframe's numbers (30 px, 130 px, half, 85 %). `None` where the
/// container is not known: no number (the DOM is being built, no layout has run) or no room (0 and below).
fn heights(container_h: f32) -> Option<Heights> {
    (container_h.is_finite() && container_h > 0.0)
        .then(|| Heights::new(container_h, PANE_COLLAPSED, PANE_PEEK, 0.0))
}

/// The tallest the bottom pane may be in a container `container_h` tall (the full detent, never below the collapsed
/// bar); a container that is not known (no number: the DOM is being built, no layout has run) puts no limit.
#[must_use]
pub fn pane_max(container_h: f32) -> f32 {
    if !container_h.is_finite() {
        return f32::MAX;
    }
    heights(container_h).map_or(PANE_COLLAPSED, |h| h.full.max(PANE_COLLAPSED))
}

/// The half detent in a container `container_h` tall, or `None` where the container is not
/// known.
#[must_use]
pub fn pane_half(container_h: f32) -> Option<f32> {
    if !container_h.is_finite() {
        return None;
    }
    Some(heights(container_h).map_or(PANE_COLLAPSED, |h| h.half.clamp(PANE_COLLAPSED, pane_max(container_h))))
}

/// The four detents of the bottom pane in a container `container_h` tall, lowest first: the
/// collapsed bar, the peek, the half and the full height. The two that need the container are
/// `NAN` while it is not known.
#[must_use]
pub fn pane_detents(container_h: f32) -> [f32; 4] {
    [
        PANE_COLLAPSED,
        PANE_PEEK.min(pane_max(container_h)),
        pane_half(container_h).unwrap_or(f32::NAN),
        if container_h.is_finite() { pane_max(container_h) } else { f32::NAN },
    ]
}

/// A pane height held between the collapsed bar and [`pane_max`]; no number (and 0, "the app
/// said nothing") is the default (the peek), a negative height the collapsed bar.
#[must_use]
pub fn clamp_pane_height(wanted: f32, container_h: f32) -> f32 {
    let wanted = if !wanted.is_finite() || wanted == 0.0 { PANE_HEIGHT_DEFAULT } else { wanted };
    wanted.clamp(PANE_COLLAPSED, pane_max(container_h))
}

/// Where a pane released at `height` settles: ON the nearest detent when it is within
/// [`PANE_SNAP`] of one, else where it is.
#[must_use]
pub fn settle_pane_height(height: f32, container_h: f32) -> f32 {
    let h = clamp_pane_height(height, container_h);
    if let Some(detents) = heights(container_h) {
        // the shared rule of a pane that stays where it was left between the detents (no fling: the pointer was lifted)
        return detents.settle_free(h, 0.0, PANE_SNAP, SheetDetent::Collapsed, SheetDetent::Full);
    }
    // a container that is not known has the two detents that need none
    let mut best = h;
    let mut best_distance = f32::MAX;
    for detent in pane_detents(container_h) {
        let distance = (detent - h).abs();
        if detent.is_finite() && distance <= PANE_SNAP && distance < best_distance {
            best = detent;
            best_distance = distance;
        }
    }
    best
}

/// What a TAP on the grip does (wireframe rule 11): the pane at its peek goes to the half, at the
/// half (or above) back to the peek, and from the collapsed bar (or anywhere below the peek) up
/// to the peek. Where the container is not known the "half" is 2.5 times the peek.
#[must_use]
pub fn toggle_pane_height(height: f32, container_h: f32) -> f32 {
    let h = clamp_pane_height(height, container_h);
    if let Some(detents) = heights(container_h) {
        return detents.toggle_peek_half(h, PANE_SNAP);
    }
    let half = pane_half(container_h).unwrap_or(PANE_PEEK * 2.5);
    if h >= half - PANE_SNAP {
        PANE_PEEK.min(pane_max(container_h))
    } else if h >= PANE_PEEK - PANE_SNAP {
        half
    } else {
        PANE_PEEK.min(pane_max(container_h))
    }
}

/// The pane's height while its grip is dragged: the height it had at the grab plus what the
/// pointer has moved UP since (the pane grows as the finger goes up).
#[must_use]
pub fn dragged_pane_height(start_h: f32, grab_y: f32, now_y: f32, container_h: f32) -> f32 {
    let start_h = clamp_pane_height(start_h, container_h);
    if let Some(detents) = heights(container_h) {
        // the shared rule: between the collapsed bar and the full detent
        return detents.dragged(start_h, grab_y, now_y, SheetDetent::Collapsed, SheetDetent::Full);
    }
    let moved = if grab_y.is_finite() && now_y.is_finite() { grab_y - now_y } else { 0.0 };
    clamp_pane_height(start_h + moved, container_h)
}

/// The right dock's width while its border is dragged: the width it had at the grab plus what the
/// pointer has moved LEFT since.
#[must_use]
pub fn dragged_preview_width(start_w: f32, grab_x: f32, now_x: f32, container_w: f32) -> f32 {
    let moved = if grab_x.is_finite() && now_x.is_finite() { grab_x - now_x } else { 0.0 };
    clamp_preview_width(start_w + moved, container_w)
}

/// [`dragged_preview_width`] for a dock at `edge`: the pane grows as the pointer goes INWARD, away
/// from the edge.
#[must_use]
pub fn dragged_preview_width_at(edge: Edge, start_w: f32, grab_x: f32, now_x: f32, container_w: f32) -> f32 {
    let moved = if grab_x.is_finite() && now_x.is_finite() { (now_x - grab_x) * edge.inward() } else { 0.0 };
    clamp_preview_width(start_w + moved, container_w)
}

/// What a key does to the pane (the APG window splitter).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum GripKey {
    /// The pane gets bigger: Left on a right dock, Up on a bottom pane.
    Grow,
    /// The pane gets smaller: Right on a right dock, Down on a bottom pane.
    Shrink,
    /// Home: the smallest the pane goes.
    ToMin,
    /// End: the biggest.
    ToMax,
}

/// How far an arrow key moves the pane, px, and with Ctrl (Cmd on macOS) held.
pub const KEY_STEP: f32 = 16.0;
pub const KEY_STEP_COARSE: f32 = 64.0;

/// The pane's size after `key` in a container `w` x `h`: held to the dock's limits. `coarse` is
/// the Ctrl / Cmd chord.
#[must_use]
pub fn step_size(dock: PreviewDock, key: GripKey, size: f32, coarse: bool, w: f32, h: f32) -> f32 {
    let step = if coarse { KEY_STEP_COARSE } else { KEY_STEP };
    let bottom = dock == PreviewDock::Bottom;
    let held = |v: f32| {
        if bottom {
            clamp_pane_height(v, h)
        } else {
            clamp_preview_width(v, w)
        }
    };
    match key {
        GripKey::Grow => held(size + step),
        GripKey::Shrink => held(size - step),
        GripKey::ToMin => {
            if bottom {
                PANE_COLLAPSED
            } else {
                PREVIEW_WIDTH_MIN
            }
        }
        GripKey::ToMax => {
            if bottom {
                pane_max(h)
            } else {
                clamp_preview_width(f32::MAX, w)
            }
        }
    }
}

#[cfg(test)]
#[path = "sidebar_layout_test.rs"]
mod sidebar_layout_test;
