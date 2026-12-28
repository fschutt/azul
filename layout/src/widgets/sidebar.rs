//! The standard Sidebar: ONE left column every heavy app shares (Mail's folders, a drive's trees,
//! a document list, a notebook's sections), so no app builds its own.
//!
//! ```text
//!  expanded                 rail: 18 px, collapsed          handle
//! ┌──────────────────┐      ┌──┐                             ┌┐
//! │ ● ● ●            │      │●●│ window controls overhang    ││
//! │ Favourites       │      │  │                             ││
//! │ ▸ Inbox      329 │      │✉ │ navigation: one button      │▌│  16 px, grab handle
//! │ ▾ Archive        │      │★ │ per row with an icon        ││
//! │   2026         4 │      │  │                             ││
//! │ ──────────────── │      │  │ (free room)                 └┘
//! │ Help             │      │──│
//! │ ◔ Sync · 82 %    │      │B │ quick access: the app's own
//! │ ◔ Drive · 64 %   │      │A │ buttons, the last is the
//! │                  │      │↶ │ nearest to the thumb
//! │                  │      │──│
//! │                  │      │◔ │ status slot: pies, badges
//! │ « Collapse       │      │» │ the toggle, always last
//! └──────────────────┘      └──┘
//! ```
//!
//! The sidebar is the FULL height of a desktop window: it runs beside the tab row and the ribbon,
//! down to the footer. It has three states ([`SidebarState`]): the icon RAIL is the collapsed one and the one an app
//! starts in (18 px, with an invisible hit slop 18 px inward and a swipe that expands it); the 16 px HANDLE is
//! supported and never part of the toggle's round unless the app asks for it.
//!
//! A PHONE has no strip of icons. Closed, its sidebar is a BAR at the foot of the window (`AppFrame` places it):
//!
//! ```text
//! ┌──────┬──────┬──────┬──────┬──────┐
//! │  ≡   │  ✉   │  ★   │  B   │  ↶   │  56 pt, icon over word, a state as a dot at the icon
//! │ Menu │Inbox │Flags │ Bold │ Undo │  the first pages, then the last tools (`bar_split`)
//! └──────┴──────┴──────┴──────┴──────┘
//! ```
//!
//! "Menu" opens the expanded state, a DRAWER that pushes the whole main view aside, never an overlay with a dim.
//! What the bar has no slot for stands in the drawer.
//!
//! # What the app gives it
//!
//! - SECTIONS ([`SidebarSection`]) of ROWS ([`SidebarRow`]): an icon (a Material name, optionally
//!   tinted), a label, a count, a disclosure triangle for a tree (the app flattens its tree: a
//!   row says its depth, whether it has children and whether they show), a selected row drawn as
//!   a rounded highlight (macOS Mail's), an optional check mark (a calendar's coloured boxes).
//!   Rows with an icon are the rail's NAVIGATION buttons, top-anchored; a row opts out with
//!   `with_in_rail(false)`.
//! - STACKED sections ([`SidebarSectionLayout::Stacked`]): each section is a sidebar of its own, one above the other in the same
//!   column. Its title stays in place and its rows scroll by themselves; open ones share the height, a closed one is its title alone.
//!   In a phone's drawer the titles fold the same way and the drawer scrolls as one.
//!   A closed section with the selected row in it says at its title which one that is.
//! - TOOLS ([`SidebarQuickAction`]): the app's own buttons (`AzWriter`: font colour, bold,
//!   highlight, size, undo). They are the BOTTOM-ALIGNED half of the sidebar. The structure of the
//!   document (sections and rows) is the top-aligned half. The tools stay at hand on every tab.
//!   In the collapsed rail the tools sit at the bottom. The app lists them in the order they are drawn and puts the most used one LAST.
//!   Each tool has an icon, a tooltip and a state (plain, a toggle off or on, disabled). It may
//!   carry a colour bar. A tool shows in the rail, in the tools zone or in both (`with_place`; the
//!   default is the rail only). In the expanded sidebar and in the phone's drawer the tools zone is
//!   a grid of buttons under the list, in groups (`with_group`). A group with a title folds when the
//!   title is pressed: the app keeps which groups are folded and hands them back (`with_closed_groups`).
//!   The zone takes at most half of the column's height and scrolls inside itself.
//! - DOCUMENT ROWS (`AzWriter`, `AzSheets`, `AzShow` list their open documents here): a row may
//!   carry its own sync PIE and a COLLABORATION icon (off / on, a click asks to switch it,
//!   [`SidebarCollab`]); in the rail the document keeps its icon and a small pie at its corner.
//!   UI only: what sync and collaboration do is the app's, nothing behind them is in the widget.
//! - The STATUS SLOT ([`SidebarStatus`]) directly above the toggle: small indicators, each a pie
//!   or a badge. WHICH ones appear is the app's data (a drive's fullness, a sync, unread mail):
//!   the widget has none of its own. A click or tap opens a short popover (the same `Dialog`
//!   popover a desktop has, on a phone too) with the app's own content or a title and a line. In a phone's
//!   bar a status that needs attention is a dot at the "Menu" button.
//! - A HELP row, a HEADER slot above the rows (an account, a "New" button), a `label` the
//!   screen reader names the landmark by.
//! - The USER AREA ([`SidebarUser`]) in the foot, under the help row and above the status slot:
//!   who is signed in as a label (a name, a short key id), then the settings and "Sign out" as
//!   icon buttons (`UserSettingsClicked`, `UserSignOutClicked`). The rail shows one
//!   account button that opens the sidebar; a phone's bar leaves it to the drawer.
//!
//! Every part is optional and each has its fixed place, top to bottom: the window controls' band,
//! the header slot, the sections, the tools zone, the help row, the user area, the status slot,
//! the toggle.
//!
//! # What it reports
//!
//! Every action goes through ONE callback ([`SidebarOnEvent`]) with a [`SidebarEvent`]; the
//! sidebar owns no state: the app keeps the state, the selection, which rows are expanded, and
//! rebuilds. The window controls of the OS (macOS's traffic lights) sit over the sidebar's top and
//! overhang the 18 px rail: `with_window_controls` keeps their band free, `header_left_pad` is
//! what the tab row keeps clear (`sidebar_layout.rs`).
//!
//! # The user's text size
//!
//! The expanded sidebar FOLLOWS the system's text size: a row, a section title and a foot row have a
//! height that is a FLOOR (28 px, 48 px for a finger), so they grow with their text, and an icon's
//! box is in `em`. The collapsed rail and the phone's bar are CHROME: their glyphs, digits and words are capped at
//! 1.3 times (`--azul-text-scale-max`, `CHROME_TEXT_SCALE_MAX` in `sidebar_layout.rs`).
//!
//! # The surface
//!
//! It takes the app's surface: by default the theme's sidebar ground (`system:sidebar-background`:
//! flora's leaf, the desktop's sidebar material), or one of the built-in materials the apps have
//! (leather, vellum, blue jeans, aluminium: [`SidebarSurface`]), or nothing at all
//! ([`SidebarSurface::Inherit`]) where the app paints one surface under everything.
//!
//! Key types: [`Sidebar`], [`SidebarSection`], [`SidebarRow`], [`SidebarQuickAction`],
//! [`SidebarStatus`], [`SidebarUser`], [`SidebarEvent`], [`SidebarOnEvent`], [`SidebarState`], [`SidebarSurface`].

use alloc::{format, string::String, vec::Vec};
use core::fmt::Write as _;

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClassVec, OptionDom, TabIndex},
    events::{FocusEventFilter, WindowEventFilter},
    refany::{OptionRefAny, RefAny},
    transient::TransientAnchor,
    window::VirtualKeyCode,
};
use azul_css::{
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut, impl_vec_partialeq,
    props::basic::color::{ColorU, OptionColorU},
    AzString,
};

pub use super::sidebar_layout::{FormFactor, SidebarState};
use super::{
    dialog::{Dialog, DialogClosedBy},
    pie_marker::{disc_dom, PieTone},
    pointer::window_point,
    roving,
    sidebar_layout::{
        bar_pages, bar_split, chrome_text_cap, column_width, controls_height, press_at_edge, sidebar_edge, swipe_opens_at,
        BarSplit, ClosedSidebar, Edge, SidebarColumnWidth, BAR_ICON_PX, BAR_SLOT_MAX, BAR_SLOT_MIN, BAR_WORD_PX,
        EXPANDED_WIDTH_DEFAULT_REM, EXPANDED_WIDTH_MAX_PERCENT,
        BUILT_FOR, TOUCH_PLATFORM,
        INDENT_PER_DEPTH, MAX_DEPTH, MAX_QUICK_ACTIONS, MAX_ROWS, MAX_STATUSES, MAX_TOOLS,
        rail_icon_px, rail_status_px, rail_width, PHONE_SCALE,
        RAIL_BUTTON_DESKTOP, RAIL_BUTTON_TOUCH, RAIL_SLOP,
        ROW_HEIGHT_DESKTOP, ROW_HEIGHT_PHONE, STATUS_PIE_PX, TOOLS_MAX_SHARE, TOOL_BUTTON_DESKTOP,
        TOOL_BUTTON_PHONE, TOOL_GLYPH_DESKTOP, TOOL_GLYPH_PHONE,
    },
    themes::{OptionUiTheme, UiTheme},
    widget_p_with_text,
};
use crate::callbacks::CallbackInfo;

/// The sidebar's root.
pub const SIDEBAR_CLASS: &str = "__azul-native-sidebar";
/// Added to the root in the expanded state.
pub const SIDEBAR_EXPANDED_CLASS: &str = "__azul-native-sidebar-expanded";
/// Added to the root in the rail state.
pub const SIDEBAR_RAIL_CLASS: &str = "__azul-native-sidebar-rail";
/// Added to the root in the 16 px handle state.
pub const SIDEBAR_HANDLE_CLASS: &str = "__azul-native-sidebar-handle";
/// Added to the root on a phone.
pub const SIDEBAR_PHONE_CLASS: &str = "__azul-native-sidebar-phone";
/// The band at the top the OS's window controls sit in (it moves the window).
pub const SIDEBAR_CONTROLS_CLASS: &str = "__azul-native-sidebar-controls";
/// The scrolling column of sections and rows (or, in the rail, of navigation buttons).
pub const SIDEBAR_LIST_CLASS: &str = "__azul-native-sidebar-list";
/// The rail's quick-access group: the app's own buttons, anchored at the bottom.
pub const SIDEBAR_QUICK_CLASS: &str = "__azul-native-sidebar-quick";
/// A quick-access button of the rail.
pub const SIDEBAR_QUICK_BUTTON_CLASS: &str = "__azul-native-sidebar-quick-button";
/// The tools zone of the expanded sidebar and the drawer: the app's quick-access buttons as a grid of
/// buttons between the list and the foot.
pub const SIDEBAR_TOOLS_CLASS: &str = "__azul-native-sidebar-tools";
/// The title of a group of tools in the tools zone.
pub const SIDEBAR_TOOLS_TITLE_CLASS: &str = "__azul-native-sidebar-tools-title";
/// A tool button of the tools zone.
pub const SIDEBAR_TOOL_BUTTON_CLASS: &str = "__azul-native-sidebar-tool-button";
/// The invisible hit slop a button of the rail reaches inward over the main view.
pub const SIDEBAR_SLOP_CLASS: &str = "__azul-native-sidebar-slop";
/// A section's title row.
pub const SIDEBAR_SECTION_CLASS: &str = "__azul-native-sidebar-section";
/// Added to the title of a closed section with the selected row in it.
pub const SIDEBAR_SECTION_CURRENT_CLASS: &str = "__azul-native-sidebar-section-current";
/// The column of stacked sections ([`SidebarSectionLayout::Stacked`]).
pub const SIDEBAR_STACK_CLASS: &str = "__azul-native-sidebar-stack";
/// One section of the stack: its title and, while it is open, its own scrolling list ([`SIDEBAR_LIST_CLASS`]).
pub const SIDEBAR_PANE_CLASS: &str = "__azul-native-sidebar-pane";
/// A row of the expanded sidebar.
pub const SIDEBAR_ROW_CLASS: &str = "__azul-native-sidebar-row";
/// Added to the selected row (and to the selected button of the rail).
pub const SIDEBAR_SELECTED_CLASS: &str = "__azul-native-sidebar-selected";
/// A row's disclosure triangle.
pub const SIDEBAR_DISCLOSURE_CLASS: &str = "__azul-native-sidebar-disclosure";
/// The room of a triangle, in a row without one whose level has one.
const SIDEBAR_DISCLOSURE_ROOM_CLASS: &str = "__azul-native-sidebar-disclosure-room";
/// A row's count.
pub const SIDEBAR_BADGE_CLASS: &str = "__azul-native-sidebar-badge";

/// The name `Sidebar::create` gives the list: the words of the engine take its place in the accessibility tree (`azul-sidebar-label`).
const DEFAULT_LABEL: &str = "Sidebar";
/// A document row's own pie (its sync state).
pub const SIDEBAR_ROW_PIE_CLASS: &str = "__azul-native-sidebar-row-pie";
/// A document row's collaboration icon.
pub const SIDEBAR_COLLAB_CLASS: &str = "__azul-native-sidebar-collab";
/// A row's state glyph at its end.
pub const SIDEBAR_STATUS_ICON_CLASS: &str = "__azul-native-sidebar-status-icon";
/// The press target around a row's state glyph (it reports `RowStatusClicked`).
pub const SIDEBAR_STATUS_BUTTON_CLASS: &str = "__azul-native-sidebar-status-button";
/// A button of the rail.
pub const SIDEBAR_BUTTON_CLASS: &str = "__azul-native-sidebar-button";
/// The hairline between the sections of the rail and over the foot.
pub const SIDEBAR_RULE_CLASS: &str = "__azul-native-sidebar-rule";
/// The foot: help, the status indicators and the toggle.
pub const SIDEBAR_FOOT_CLASS: &str = "__azul-native-sidebar-foot";
/// A status indicator, a pie or a badge (its invoker; in the rail a button, expanded a row).
pub const SIDEBAR_STATUS_CLASS: &str = "__azul-native-sidebar-status";
/// A status indicator that is a badge.
pub const SIDEBAR_STATUS_BADGE_CLASS: &str = "__azul-native-sidebar-status-badge";
/// The status popover's content.
pub const SIDEBAR_POPOVER_CLASS: &str = "__azul-native-sidebar-popover";
/// The help button.
pub const SIDEBAR_HELP_CLASS: &str = "__azul-native-sidebar-help";
/// The user area of the foot, and the rail's account button.
pub const SIDEBAR_USER_CLASS: &str = "__azul-native-sidebar-user";
/// The settings button of the user area.
pub const SIDEBAR_USER_SETTINGS_CLASS: &str = "__azul-native-sidebar-user-settings";
/// The sign-out button of the user area.
pub const SIDEBAR_USER_SIGN_OUT_CLASS: &str = "__azul-native-sidebar-user-sign-out";
/// The toggle between the rail and the expanded sidebar.
pub const SIDEBAR_TOGGLE_CLASS: &str = "__azul-native-sidebar-toggle";
/// The handle's grab pill.
pub const SIDEBAR_GRAB_CLASS: &str = "__azul-native-sidebar-grab";
/// The closed sidebar of a phone: the bar at the foot of the window.
pub const SIDEBAR_BAR_CLASS: &str = "__azul-native-sidebar-bar";
/// The word of a slot of the bar.
pub const SIDEBAR_BAR_WORD_CLASS: &str = "__azul-native-sidebar-bar-word";
/// The dot at the bar's "Menu" button: a status of the sidebar needs attention.
pub const SIDEBAR_BAR_DOT_CLASS: &str = "__azul-native-sidebar-bar-dot";

/// The room above a stacked section's title, px.
const PANE_TITLE_GAP_PX: f32 = 8.0;
/// The height of a stacked section's title with its margins, px, at the default text size: 24, the room above it and 2 below.
const PANE_TITLE_PX: f32 = 26.0 + PANE_TITLE_GAP_PX;
/// The room above and below the rows of a list, px.
const PANE_LIST_PAD_PX: f32 = 12.0;
/// How many rows an open section of a stack keeps in a short window.
const PANE_MIN_ROWS: usize = 3;

/// The dot at the corner of a row's icon (a document's save state, a person's presence), px: on a desktop and on a phone. It is
/// large enough to carry a small mark of its own ([`dot_glyph`]), so the state does not rest on the colour alone.
const STATE_DOT_PX: f32 = 9.0;
const STATE_DOT_PX_PHONE: f32 = 12.0;

// ---------------------------------------------------------------------------
// The surface
// ---------------------------------------------------------------------------

/// What the sidebar is painted with.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarSurface {
    /// The theme's sidebar ground: `system:sidebar-background` (flora's leaf, the desktop's sidebar
    /// material), with the theme's selection and ink.
    #[default]
    Theme,
    /// Transparent surface that lets the parent window background show through.
    Inherit,
    /// The leather the tab strip lies on.
    Leather,
    /// Blue jeans.
    BlueJeans,
    /// Brushed aluminium.
    Aluminium,
    /// Vellum, a page of parchment.
    Vellum,
}

/// How a surface paints the parts of the sidebar: the declarations of the root, the ink of a
/// row, the wash under the pointer and the one under the selected row.
struct SurfaceLook {
    /// Root declarations (background, ink).
    root: &'static str,
    /// The ink of `root` as a colour of its own: what a mark that is drawn in the ink (a grip) paints with. `background: currentColor` is
    /// no value the CSS parser knows: the declaration was dropped and the mark was not there.
    ink: &'static str,
    /// The wash of a row under the pointer.
    hover: &'static str,
    /// The selected row's fill.
    selected: &'static str,
    /// The secondary ink: section titles, counts, icons at rest.
    quiet: &'static str,
    /// The colour of an icon that is active (the shown document's, a toggle that is on): the icon itself is coloured,
    /// no tile is laid behind it.
    active: &'static str,
}

/// The leather's tint is the tab strip's (`tabs::leather_tint_css`): a soft cool white by day, a deep charcoal at night.
static LOOK_THEME: SurfaceLook = SurfaceLook {
    root: "background: system:sidebar-background; color: system:text;",
    ink: "system:text",
    hover: "rgba(127, 127, 127, 0.16)",
    selected: "system:sidebar-selection",
    quiet: "system:secondary-text",
    active: "system:accent",
};
static LOOK_INHERIT: SurfaceLook = SurfaceLook {
    root: "color: system:text;",
    ink: "system:text",
    hover: "rgba(127, 127, 127, 0.16)",
    selected: "rgba(127, 127, 127, 0.28)",
    quiet: "system:secondary-text",
    active: "system:accent",
};
static LOOK_LEATHER: SurfaceLook = SurfaceLook {
    root: concat!("background: builtin(leather); color: system:text; ", crate::widgets::tabs::leather_tint_css!()),
    ink: "system:text",
    hover: "rgba(127, 127, 127, 0.18)",
    selected: "rgba(127, 127, 127, 0.30)",
    quiet: "system:secondary-text",
    active: "system:accent",
};
static LOOK_JEANS: SurfaceLook = SurfaceLook {
    root: "background: builtin(bluejeans); color: #eef2fa;",
    ink: "#eef2fa",
    hover: "rgba(255, 255, 255, 0.14)",
    selected: "rgba(255, 255, 255, 0.26)",
    quiet: "#c3cde3",
    active: "#ffd37a",
};
static LOOK_ALUMINIUM: SurfaceLook = SurfaceLook {
    root: "background: builtin(aluminium); color: #1d1f22;",
    ink: "#1d1f22",
    hover: "rgba(0, 0, 0, 0.10)",
    selected: "rgba(0, 0, 0, 0.20)",
    quiet: "#4a4f57",
    active: "#1f5fc4",
};
static LOOK_VELLUM: SurfaceLook = SurfaceLook {
    root: "background: builtin(vellum-leaf); color: #2b2a26;",
    ink: "#2b2a26",
    hover: "rgba(60, 50, 30, 0.10)",
    selected: "rgba(60, 50, 30, 0.20)",
    quiet: "#6b6657",
    active: "#1f5fc4",
};

impl SidebarSurface {
    /// The declarations that paint a pane in this surface: its ground and its ink (what the
    /// Preview's pane wears too).
    pub(crate) fn root_css(self) -> &'static str {
        self.look().root
    }

    /// The ink of [`Self::root_css`] as a colour a declaration can take (`background: <ink>` for a grip that is drawn in it).
    pub(crate) fn ink(self) -> &'static str {
        self.look().ink
    }

    fn look(self) -> &'static SurfaceLook {
        match self {
            Self::Theme => &LOOK_THEME,
            Self::Inherit => &LOOK_INHERIT,
            Self::Leather => &LOOK_LEATHER,
            Self::BlueJeans => &LOOK_JEANS,
            Self::Aluminium => &LOOK_ALUMINIUM,
            Self::Vellum => &LOOK_VELLUM,
        }
    }
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// A row's mark: a check box in front of the icon (a calendar's coloured boxes).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarRowMark {
    /// No mark.
    #[default]
    None,
    /// An empty box (the calendar is hidden).
    Unchecked,
    /// A ticked box (the calendar shows).
    Checked,
}

/// UI-only collaboration toggle on a document row (actual sync transport lives outside the
/// widget).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarCollab {
    /// The row has no collaboration icon.
    #[default]
    None,
    /// Collaboration is off: the icon invites ("activate collaboration").
    Off,
    /// Collaboration is on: the icon is lit.
    On,
}

/// One row of the sidebar: a destination, a folder of a tree, a tool, an open document.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarRow {
    /// The label ("Inbox").
    pub label: AzString,
    /// The icon, a Material name (`Dom::create_icon`); empty for none. A row with an icon is a
    /// button of the rail.
    pub icon: AzString,
    /// The count after the label ("329"); empty for none.
    pub badge: AzString,
    /// What the rail's button says under the pointer and on a long press; empty: the label.
    pub tooltip: AzString,
    /// A glyph at the row's end that says the row's own state (a cloud drive's: syncing, locked,
    /// connected; a Material name); empty for none.
    pub status_icon: AzString,
    /// What the status glyph says: its accessible name.
    pub status_tip: AzString,
    /// The DOM id of the row's node (of its rail button while the sidebar is the rail): what a
    /// scenario or a test addresses the row by (`#id`); empty for none.
    pub dom_id: AzString,
    /// What the app calls this row: handed back in every event about it.
    pub tag: usize,
    /// How deep a tree row is, 0 at the top (held to `MAX_DEPTH`).
    pub depth: usize,
    /// A check box before the icon.
    pub mark: SidebarRowMark,
    /// Progress fraction in `0.0..=1.0` for this row's status pie; negative or non-finite values
    /// omit the pie.
    pub pie_fraction: f32,
    /// What the row's pie means: its colour, and whether it breathes.
    pub pie_tone: PieTone,
    /// The row's collaboration icon: none, off or on.
    pub collab: SidebarCollab,
    /// A colour for the icon (Mail's blue, a calendar's colour); none: the sidebar's ink.
    pub tint: OptionColorU,
    /// Whether the row has children: it shows a disclosure triangle.
    pub has_children: bool,
    /// Whether the children show (the triangle points down).
    pub expanded: bool,
    /// Whether this is the row the main view shows: a rounded highlight.
    pub selected: bool,
    /// Whether the row is a button of the rail (a row with an icon is by default).
    pub in_rail: bool,
    /// Whether items dragged from elsewhere in the window can be dropped on the row: it accepts
    /// the drag and reports [`SidebarEventKind::RowDropped`].
    pub accepts_drops: bool,
    /// Whether the label is in the quiet ink of the icons: a row that is a command at the foot of a
    /// section ("New list"), not a destination.
    pub quiet: bool,
}

impl_option!(SidebarRow, OptionSidebarRow, copy = false, [Debug, Clone, PartialEq]);
impl_vec!(
    SidebarRow,
    SidebarRowVec,
    SidebarRowVecDestructor,
    SidebarRowVecDestructorType,
    SidebarRowVecSlice,
    OptionSidebarRow
);
impl_vec_clone!(SidebarRow, SidebarRowVec, SidebarRowVecDestructor);
impl_vec_debug!(SidebarRow, SidebarRowVec);
impl_vec_partialeq!(SidebarRow, SidebarRowVec);
impl_vec_mut!(SidebarRow, SidebarRowVec);

impl SidebarRow {
    /// A row labelled `label`: no icon, no count, at the top level, not selected.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SidebarRow` instance ready for configuration or use.
    #[must_use]
    pub const fn create(label: AzString) -> Self {
        Self {
            label,
            icon: AzString::from_const_str(""),
            tint: OptionColorU::None,
            badge: AzString::from_const_str(""),
            tag: 0,
            depth: 0,
            has_children: false,
            expanded: false,
            selected: false,
            mark: SidebarRowMark::None,
            in_rail: true,
            tooltip: AzString::from_const_str(""),
            pie_fraction: -1.0,
            pie_tone: PieTone::Accent,
            collab: SidebarCollab::None,
            status_icon: AzString::from_const_str(""),
            status_tip: AzString::from_const_str(""),
            dom_id: AzString::from_const_str(""),
            accepts_drops: false,
            quiet: false,
        }
    }

    /// The icon, a Material name.
    pub fn set_icon(&mut self, icon: AzString) {
        self.icon = icon;
    }

    /// [`Self::set_icon`] for the builder chain.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.set_icon(icon);
        self
    }

    /// A colour for the icon.
    pub const fn set_tint(&mut self, tint: ColorU) {
        self.tint = OptionColorU::Some(tint);
    }

    /// [`Self::set_tint`] for the builder chain.
    #[must_use]
    pub const fn with_tint(mut self, tint: ColorU) -> Self {
        self.set_tint(tint);
        self
    }

    /// The count after the label.
    pub fn set_badge(&mut self, badge: AzString) {
        self.badge = badge;
    }

    /// [`Self::set_badge`] for the builder chain.
    #[must_use]
    pub fn with_badge(mut self, badge: AzString) -> Self {
        self.set_badge(badge);
        self
    }

    /// What the app calls this row.
    pub const fn set_tag(&mut self, tag: usize) {
        self.tag = tag;
    }

    /// [`Self::set_tag`] for the builder chain.
    #[must_use]
    pub const fn with_tag(mut self, tag: usize) -> Self {
        self.set_tag(tag);
        self
    }

    /// How deep a tree row is.
    pub const fn set_depth(&mut self, depth: usize) {
        self.depth = depth;
    }

    /// [`Self::set_depth`] for the builder chain.
    #[must_use]
    pub const fn with_depth(mut self, depth: usize) -> Self {
        self.set_depth(depth);
        self
    }

    /// The row has children (a disclosure triangle), shown or not.
    pub const fn set_disclosure(&mut self, expanded: bool) {
        self.has_children = true;
        self.expanded = expanded;
    }

    /// [`Self::set_disclosure`] for the builder chain.
    #[must_use]
    pub const fn with_disclosure(mut self, expanded: bool) -> Self {
        self.set_disclosure(expanded);
        self
    }

    /// Whether this row is the selected one.
    pub const fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }

    /// [`Self::set_selected`] for the builder chain.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.set_selected(selected);
        self
    }

    /// A check box before the icon.
    pub const fn set_mark(&mut self, mark: SidebarRowMark) {
        self.mark = mark;
    }

    /// [`Self::set_mark`] for the builder chain.
    #[must_use]
    pub const fn with_mark(mut self, mark: SidebarRowMark) -> Self {
        self.set_mark(mark);
        self
    }

    /// Whether the row is a button of the rail.
    pub const fn set_in_rail(&mut self, in_rail: bool) {
        self.in_rail = in_rail;
    }

    /// [`Self::set_in_rail`] for the builder chain.
    #[must_use]
    pub const fn with_in_rail(mut self, in_rail: bool) -> Self {
        self.set_in_rail(in_rail);
        self
    }

    /// What the rail's button says under the pointer.
    pub fn set_tooltip(&mut self, tooltip: AzString) {
        self.tooltip = tooltip;
    }

    /// [`Self::set_tooltip`] for the builder chain.
    #[must_use]
    pub fn with_tooltip(mut self, tooltip: AzString) -> Self {
        self.set_tooltip(tooltip);
        self
    }

    /// The row's own pie: how far its sync has come, and what that means.
    pub const fn set_pie(&mut self, fraction: f32, tone: PieTone) {
        self.pie_fraction = fraction;
        self.pie_tone = tone;
    }

    /// [`Self::set_pie`] for the builder chain.
    #[must_use]
    pub const fn with_pie(mut self, fraction: f32, tone: PieTone) -> Self {
        self.set_pie(fraction, tone);
        self
    }

    /// The row's collaboration icon.
    pub const fn set_collab(&mut self, collab: SidebarCollab) {
        self.collab = collab;
    }

    /// [`Self::set_collab`] for the builder chain.
    #[must_use]
    pub const fn with_collab(mut self, collab: SidebarCollab) -> Self {
        self.set_collab(collab);
        self
    }

    /// A glyph at the row's end that says its state, with what it says.
    pub fn set_status(&mut self, icon: AzString, tip: AzString) {
        self.status_icon = icon;
        self.status_tip = tip;
    }

    /// [`Self::set_status`] for the builder chain.
    #[must_use]
    pub fn with_status(mut self, icon: AzString, tip: AzString) -> Self {
        self.set_status(icon, tip);
        self
    }

    /// The DOM id of the row's node (of its rail button while the sidebar is the rail): what a
    /// scenario or a test addresses the row by.
    pub fn set_dom_id(&mut self, dom_id: AzString) {
        self.dom_id = dom_id;
    }

    /// [`Self::set_dom_id`] for the builder chain.
    #[must_use]
    pub fn with_dom_id(mut self, dom_id: AzString) -> Self {
        self.set_dom_id(dom_id);
        self
    }

    /// Whether items dragged over the row can be dropped on it.
    pub const fn set_accepts_drops(&mut self, accepts: bool) {
        self.accepts_drops = accepts;
    }

    /// [`Self::set_accepts_drops`] for the builder chain.
    #[must_use]
    pub const fn with_accepts_drops(mut self, accepts: bool) -> Self {
        self.set_accepts_drops(accepts);
        self
    }

    /// Whether the label is in the quiet ink of the icons (a command row at the foot of a section).
    pub const fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    /// [`Self::set_quiet`] for the builder chain.
    #[must_use]
    pub const fn with_quiet(mut self, quiet: bool) -> Self {
        self.set_quiet(quiet);
        self
    }

    /// Whether the row has its own pie.
    #[must_use]
    pub fn has_pie(&self) -> bool {
        self.pie_fraction.is_finite() && self.pie_fraction >= 0.0
    }

    /// Whether this row is a button of the rail: a row with an icon that did not opt out, at the
    /// top level of its tree.
    #[must_use]
    pub fn is_rail_button(&self) -> bool {
        self.in_rail && self.depth == 0 && !self.icon.as_str().is_empty()
    }

    /// What the rail's button says: its tooltip, or its label.
    #[must_use]
    pub fn rail_name(&self) -> &str {
        if self.tooltip.as_str().is_empty() {
            self.label.as_str()
        } else {
            self.tooltip.as_str()
        }
    }
}

/// A section: a small title over its rows.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarSection {
    /// The title ("Favourites"); empty for a section without a title (its rows stand under the
    /// hairline of the one before).
    pub title: AzString,
    /// The rows.
    pub rows: SidebarRowVec,
    /// The DOM id of a stacked section's title (`#id`); empty for none.
    pub dom_id: AzString,
    /// A glyph at the title's end that says how a stacked section stands (something in it needs a look; a Material name); empty for none.
    pub status_icon: AzString,
    /// What the status glyph says: its accessible name.
    pub status_tip: AzString,
    /// Whether the title hides and shows the rows (macOS Mail's "Hide").
    pub collapsible: bool,
    /// Whether a collapsible section shows its rows.
    pub open: bool,
}

impl_option!(SidebarSection, OptionSidebarSection, copy = false, [Debug, Clone, PartialEq]);
impl_vec!(
    SidebarSection,
    SidebarSectionVec,
    SidebarSectionVecDestructor,
    SidebarSectionVecDestructorType,
    SidebarSectionVecSlice,
    OptionSidebarSection
);
impl_vec_clone!(SidebarSection, SidebarSectionVec, SidebarSectionVecDestructor);
impl_vec_debug!(SidebarSection, SidebarSectionVec);
impl_vec_partialeq!(SidebarSection, SidebarSectionVec);
impl_vec_mut!(SidebarSection, SidebarSectionVec);

impl SidebarSection {
    /// An open section `title` with no rows.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SidebarSection` instance ready for configuration or use.
    #[must_use]
    pub const fn create(title: AzString) -> Self {
        Self {
            title,
            rows: SidebarRowVec::from_const_slice(&[]),
            dom_id: AzString::from_const_str(""),
            status_icon: AzString::from_const_str(""),
            status_tip: AzString::from_const_str(""),
            collapsible: false,
            open: true,
        }
    }

    /// Appends a row.
    pub fn add_row(&mut self, row: SidebarRow) {
        let mut v = self.rows.clone().into_library_owned_vec();
        v.push(row);
        self.rows = SidebarRowVec::from_vec(v);
    }

    /// [`Self::add_row`] for the builder chain.
    #[must_use]
    pub fn with_row(mut self, row: SidebarRow) -> Self {
        self.add_row(row);
        self
    }

    /// Replaces the rows.
    pub fn set_rows(&mut self, rows: SidebarRowVec) {
        self.rows = rows;
    }

    /// [`Self::set_rows`] for the builder chain.
    #[must_use]
    pub fn with_rows(mut self, rows: SidebarRowVec) -> Self {
        self.set_rows(rows);
        self
    }

    /// The title hides and shows the rows; `open` says whether they show.
    pub const fn set_collapsible(&mut self, open: bool) {
        self.collapsible = true;
        self.open = open;
    }

    /// [`Self::set_collapsible`] for the builder chain.
    #[must_use]
    pub const fn with_collapsible(mut self, open: bool) -> Self {
        self.set_collapsible(open);
        self
    }

    /// The DOM id of the title's node.
    pub fn set_dom_id(&mut self, dom_id: AzString) {
        self.dom_id = dom_id;
    }

    /// [`Self::set_dom_id`] for the builder chain.
    #[must_use]
    pub fn with_dom_id(mut self, dom_id: AzString) -> Self {
        self.set_dom_id(dom_id);
        self
    }

    /// A glyph at the title's end and what it says.
    pub fn set_status(&mut self, icon: AzString, tip: AzString) {
        self.status_icon = icon;
        self.status_tip = tip;
    }

    /// [`Self::set_status`] for the builder chain.
    #[must_use]
    pub fn with_status(mut self, icon: AzString, tip: AzString) -> Self {
        self.set_status(icon, tip);
        self
    }

    /// Whether the rows show: a section that never folds always shows them.
    #[must_use]
    pub const fn shows_rows(&self) -> bool {
        !self.collapsible || self.open
    }

    /// The selected row, while the section is closed over it.
    fn hidden_selected(&self) -> Option<&SidebarRow> {
        if self.shows_rows() {
            return None;
        }
        self.rows.as_ref().iter().find(|row| row.selected)
    }
}

/// How the expanded sidebar places its sections.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarSectionLayout {
    /// All in one list that scrolls as a whole.
    #[default]
    List,
    /// Each is a sidebar of its own, stacked in the column: the title stays, the rows scroll by themselves, and the open ones share the
    /// height. A phone's drawer scrolls as one.
    Stacked,
}

/// What a status indicator looks like.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarStatusShape {
    /// A pie: how far something is (a sync, a drive's fullness, a battery).
    #[default]
    Pie,
    /// A badge: a few characters in a pill of the tone's colour (a count of unread, "!"); no text
    /// is a dot.
    Badge,
}

/// Application-supplied status indicator (progress pie or short badge) displayed above the
/// sidebar toggle.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct SidebarStatus {
    /// What it is ("Sync"): the accessible name, the popover's title when it has no content of its
    /// own, and the label of the expanded row.
    pub label: AzString,
    /// Label beside the pie in the expanded sidebar (such as `"82 %"`) or text inside a badge
    /// (first three characters drawn); empty to omit.
    pub text: AzString,
    /// A line of detail under the title in the default popover; empty for none.
    pub detail: AzString,
    /// The popover's content when it is more than a title and a line: the app's own `Dom`.
    pub popover: OptionDom,
    /// How far, 0 to 1: the pie's wedge (a badge ignores it).
    pub fraction: f32,
    /// What the number means: the colour, and whether a pie breathes.
    pub tone: PieTone,
    /// A pie or a badge.
    pub shape: SidebarStatusShape,
}

impl_option!(SidebarStatus, OptionSidebarStatus, copy = false, [Debug, Clone]);
impl_vec!(
    SidebarStatus,
    SidebarStatusVec,
    SidebarStatusVecDestructor,
    SidebarStatusVecDestructorType,
    SidebarStatusVecSlice,
    OptionSidebarStatus
);
impl_vec_clone!(SidebarStatus, SidebarStatusVec, SidebarStatusVecDestructor);
impl_vec_debug!(SidebarStatus, SidebarStatusVec);
impl_vec_mut!(SidebarStatus, SidebarStatusVec);

impl SidebarStatus {
    /// A pie `fraction` full in `tone`, named `label`, with no text and the default popover.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `fraction` - Fraction value as `f32` (for example `1.0`).
    /// * `tone` - Tone parameter (`PieTone`, passed as `PieTone`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SidebarStatus` instance ready for configuration or use.
    #[must_use]
    pub const fn create(label: AzString, fraction: f32, tone: PieTone) -> Self {
        Self {
            label,
            text: AzString::from_const_str(""),
            detail: AzString::from_const_str(""),
            popover: OptionDom::None,
            fraction,
            tone,
            shape: SidebarStatusShape::Pie,
        }
    }

    /// A badge of `text` in `tone`, named `label`, with the default popover.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `tone` - Tone parameter (`PieTone`, passed as `PieTone`).
    ///
    /// # Returns
    ///
    /// A new `SidebarStatus` instance initialized via `badge` (for example `SidebarStatus::badge(...)`).
    #[must_use]
    pub const fn badge(label: AzString, text: AzString, tone: PieTone) -> Self {
        Self {
            label,
            text,
            detail: AzString::from_const_str(""),
            popover: OptionDom::None,
            fraction: 0.0,
            tone,
            shape: SidebarStatusShape::Badge,
        }
    }

    /// The short text beside the pie of the expanded sidebar (the text of a badge).
    pub fn set_text(&mut self, text: AzString) {
        self.text = text;
    }

    /// [`Self::set_text`] for the builder chain.
    #[must_use]
    pub fn with_text(mut self, text: AzString) -> Self {
        self.set_text(text);
        self
    }

    /// A line of detail for the default popover.
    pub fn set_detail(&mut self, detail: AzString) {
        self.detail = detail;
    }

    /// [`Self::set_detail`] for the builder chain.
    #[must_use]
    pub fn with_detail(mut self, detail: AzString) -> Self {
        self.set_detail(detail);
        self
    }

    /// The popover's own content.
    pub fn set_popover(&mut self, content: Dom) {
        self.popover = OptionDom::Some(content);
    }

    /// [`Self::set_popover`] for the builder chain.
    #[must_use]
    pub fn with_popover(mut self, content: Dom) -> Self {
        self.set_popover(content);
        self
    }

    /// A pie or a badge.
    pub const fn set_shape(&mut self, shape: SidebarStatusShape) {
        self.shape = shape;
    }

    /// [`Self::set_shape`] for the builder chain.
    #[must_use]
    pub const fn with_shape(mut self, shape: SidebarStatusShape) -> Self {
        self.set_shape(shape);
        self
    }

    /// What a screen reader says: the label and the text.
    fn spoken(&self) -> String {
        if self.text.as_str().is_empty() {
            String::from(self.label.as_str())
        } else {
            format!("{}, {}", self.label.as_str(), self.text.as_str())
        }
    }
}

/// What a quick-access button is doing.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarQuickState {
    /// A plain button (Undo, a colour picker): it does something when pressed and has no state.
    #[default]
    Plain,
    /// A toggle that is off (Bold).
    Off,
    /// A toggle that is on: drawn pressed.
    On,
    /// Dimmed and non-interactive; pressing emits no event.
    Disabled,
}

/// Where a tool shows.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SidebarToolPlace {
    /// Only in the collapsed rail. The expanded sidebar leaves the tool out.
    #[default]
    Rail,
    /// Only in the tools zone of the expanded sidebar and the drawer.
    Zone,
    /// In the rail and in the tools zone.
    Both,
}

impl SidebarToolPlace {
    /// Whether the collapsed rail shows a tool with this place.
    #[must_use]
    pub(crate) const fn in_rail(self) -> bool {
        matches!(self, Self::Rail | Self::Both)
    }

    /// Whether the tools zone shows a tool with this place.
    #[must_use]
    pub(crate) const fn in_zone(self) -> bool {
        matches!(self, Self::Zone | Self::Both)
    }
}

/// A tool of the sidebar: a button of the collapsed rail and of the tools zone of the expanded sidebar.
///
/// The tools are the bottom-aligned half of the sidebar.
/// They hold the formatting and the actions that stay at hand on every tab.
/// The structure of the document is the list above them.
/// In the rail the tools sit at the bottom, above the status slot.
/// The last tool is the nearest to the thumb of an upright phone.
/// In the expanded sidebar and in the phone's drawer the tools are a grid of buttons under the list, in groups.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarQuickAction {
    /// What it is called: the tooltip and the screen reader's name ("Bold").
    pub label: AzString,
    /// The icon, a Material name (`Dom::create_icon`).
    pub icon: AzString,
    /// The group of the tool ("Character", "Paragraph"): the title over the group's buttons in the expanded sidebar.
    /// Tools that follow each other with the same group form one group.
    /// An empty group has no title. The rail shows no titles.
    pub group: AzString,
    /// What the app calls this action: handed back in the event.
    pub tag: usize,
    /// A toggle's state, or `Plain`, or `Disabled`.
    pub state: SidebarQuickState,
    /// Where the tool shows: in the rail only (the default), in the tools zone only, or in both.
    pub place: SidebarToolPlace,
    /// A colour bar under the icon (the current font colour, the highlight colour); none for no
    /// bar.
    pub swatch: OptionColorU,
}

impl_option!(SidebarQuickAction, OptionSidebarQuickAction, copy = false, [Debug, Clone, PartialEq]);
impl_vec!(
    SidebarQuickAction,
    SidebarQuickActionVec,
    SidebarQuickActionVecDestructor,
    SidebarQuickActionVecDestructorType,
    SidebarQuickActionVecSlice,
    OptionSidebarQuickAction
);
impl_vec_clone!(SidebarQuickAction, SidebarQuickActionVec, SidebarQuickActionVecDestructor);
impl_vec_debug!(SidebarQuickAction, SidebarQuickActionVec);
impl_vec_partialeq!(SidebarQuickAction, SidebarQuickActionVec);
impl_vec_mut!(SidebarQuickAction, SidebarQuickActionVec);

impl SidebarQuickAction {
    /// A plain button named `label` with the icon `icon`.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `icon` - Icon string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SidebarQuickAction` instance ready for configuration or use.
    #[must_use]
    pub const fn create(label: AzString, icon: AzString) -> Self {
        Self {
            label,
            icon,
            tag: 0,
            state: SidebarQuickState::Plain,
            swatch: OptionColorU::None,
            group: AzString::from_const_str(""),
            place: SidebarToolPlace::Rail,
        }
    }

    /// What the app calls this action.
    pub const fn set_tag(&mut self, tag: usize) {
        self.tag = tag;
    }

    /// [`Self::set_tag`] for the builder chain.
    #[must_use]
    pub const fn with_tag(mut self, tag: usize) -> Self {
        self.set_tag(tag);
        self
    }

    /// A toggle's state, `Plain` or `Disabled`.
    pub const fn set_state(&mut self, state: SidebarQuickState) {
        self.state = state;
    }

    /// [`Self::set_state`] for the builder chain.
    #[must_use]
    pub const fn with_state(mut self, state: SidebarQuickState) -> Self {
        self.set_state(state);
        self
    }

    /// The colour bar under the icon.
    pub const fn set_swatch(&mut self, swatch: ColorU) {
        self.swatch = OptionColorU::Some(swatch);
    }

    /// [`Self::set_swatch`] for the builder chain.
    #[must_use]
    pub const fn with_swatch(mut self, swatch: ColorU) -> Self {
        self.set_swatch(swatch);
        self
    }

    /// The group of the tool: the title over its buttons in the expanded sidebar.
    pub fn set_group(&mut self, group: AzString) {
        self.group = group;
    }

    /// [`Self::set_group`] for the builder chain.
    #[must_use]
    pub fn with_group(mut self, group: AzString) -> Self {
        self.set_group(group);
        self
    }

    /// Where the tool shows: in the rail only (the default), in the tools zone only, or in both.
    pub const fn set_place(&mut self, place: SidebarToolPlace) {
        self.place = place;
    }

    /// [`Self::set_place`] for the builder chain.
    #[must_use]
    pub const fn with_place(mut self, place: SidebarToolPlace) -> Self {
        self.set_place(place);
        self
    }
}

// ---------------------------------------------------------------------------
// The user area
// ---------------------------------------------------------------------------

/// The user area in the sidebar's foot: who is signed in, the account's settings and "Sign out".
///
/// The label is a LABEL (a name, a short key id), never a sentence.
/// The settings and the sign-out are icon buttons: their words are the tooltip and the accessible name.
/// A part with empty words is left out. A user area with nothing in it is not drawn.
/// The collapsed rail of a desktop shows one account button, which opens the sidebar.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarUser {
    /// Who is signed in: a name or a short key id ("4e0c fcb4 e5f0").
    pub label: AzString,
    /// The icon in front of the label and of the rail's button, a Material name; empty is `account_circle`.
    pub icon: AzString,
    /// What the settings button is called (its tooltip and its accessible name); empty for no settings button.
    pub settings: AzString,
    /// What the sign-out button is called (its tooltip and its accessible name); empty for no sign-out button.
    pub sign_out: AzString,
}

impl SidebarUser {
    /// A user area that says `label`: no settings button and no sign-out button yet.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SidebarUser` instance ready for configuration or use.
    #[must_use]
    pub const fn create(label: AzString) -> Self {
        Self {
            label,
            icon: AzString::from_const_str(""),
            settings: AzString::from_const_str(""),
            sign_out: AzString::from_const_str(""),
        }
    }

    /// The icon in front of the label and of the rail's button, a Material name.
    pub fn set_icon(&mut self, icon: AzString) {
        self.icon = icon;
    }

    /// [`Self::set_icon`] for the builder chain.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.set_icon(icon);
        self
    }

    /// A settings button named `name` (its tooltip and its accessible name).
    pub fn set_settings(&mut self, name: AzString) {
        self.settings = name;
    }

    /// [`Self::set_settings`] for the builder chain.
    #[must_use]
    pub fn with_settings(mut self, name: AzString) -> Self {
        self.set_settings(name);
        self
    }

    /// A sign-out button named `name` (its tooltip and its accessible name).
    pub fn set_sign_out(&mut self, name: AzString) {
        self.sign_out = name;
    }

    /// [`Self::set_sign_out`] for the builder chain.
    #[must_use]
    pub fn with_sign_out(mut self, name: AzString) -> Self {
        self.set_sign_out(name);
        self
    }

    /// Whether there is nothing to draw: no label and no button.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.label.as_str().is_empty() && self.settings.as_str().is_empty() && self.sign_out.as_str().is_empty()
    }

    /// The icon of the user area: the app's, or `account_circle`.
    fn icon_name(&self) -> &str {
        if self.icon.as_str().is_empty() {
            "account_circle"
        } else {
            self.icon.as_str()
        }
    }
}

impl Default for SidebarUser {
    fn default() -> Self {
        Self::create(AzString::from_const_str(""))
    }
}

// ---------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------

/// What happened on the sidebar.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum SidebarEventKind {
    /// Row (or rail button) was clicked: `index` is its flat position across all sections in
    /// order (including closed sections), and `tag` is its caller tag.
    RowClicked,
    /// A disclosure triangle (or Left / Right on a row): `index` and `tag` name the row, `expand`
    /// says whether the children should show now.
    RowToggled,
    /// A collapsible section's title: `index` is the section, `expand` whether it should open.
    SectionToggled,
    /// The toggle, the handle or the pushed main view (on a phone): `state` is the state the
    /// sidebar asks to be in.
    StateChanged,
    /// The help row.
    HelpClicked,
    /// A row was pressed and held (a phone's long press: the app opens its quick-action sheet).
    RowLongPressed,
    /// A row's state glyph was pressed (a drive's state, a worksheet's pen): the app shows what
    /// it says or opens what it edits; the row under it keeps its place.
    RowStatusClicked,
    /// A row's collaboration icon: `index` and `tag` name the row, `expand` says whether
    /// collaboration should be on now.
    RowCollabToggled,
    /// A tool: a button of the rail or of the tools zone.
    /// `index` is its place in the list the app gave, and `tag` its tag.
    /// `expand` says whether a toggle should be on now (a plain button: false).
    QuickAction,
    /// A right click on a row (or its rail button): the app opens the row's menu at the
    /// pointer (`CallbackInfo::open_menu`).
    RowMenuRequested,
    /// Items dragged in the window were dropped on a row that accepts drops
    /// ([`SidebarRow::accepts_drops`]); `CallbackInfo::get_key_modifiers` says copy or move.
    RowDropped,
    /// The title of a group of tools was pressed.
    /// `index` is the group's place among the groups of the tools zone, counted from 0, and `tag` is the tag of its first tool.
    /// `expand` says whether the group should be open now.
    /// The app keeps the answer and hands it back in [`Sidebar::closed_groups`].
    ToolGroupToggled,
    /// The settings button of the user area ([`SidebarUser::settings`]): the app opens the account's settings.
    UserSettingsClicked,
    /// The sign-out button of the user area ([`SidebarUser::sign_out`]): the app signs the account out.
    UserSignOutClicked,
}

/// One report of the sidebar.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct SidebarEvent {
    /// What happened.
    pub kind: SidebarEventKind,
    /// The row's place (`RowClicked`, `RowToggled`, `RowLongPressed`) or the section's
    /// (`SectionToggled`); 0 otherwise.
    pub index: usize,
    /// The row's tag; 0 otherwise.
    pub tag: usize,
    /// The new open state (`RowToggled`, `SectionToggled`), the state a toggle is asked to take
    /// (`RowCollabToggled`, `QuickAction`); false otherwise.
    pub expand: bool,
    /// The state asked for (`StateChanged`); the current one otherwise.
    pub state: SidebarState,
}

/// Callback invoked for every action on the sidebar.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Event payload `SidebarEvent` describing the user action or widget state transition.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type SidebarOnEventCallbackType = extern "C" fn(RefAny, CallbackInfo, SidebarEvent) -> Update;
impl_widget_callback!(
    SidebarOnEvent,
    OptionSidebarOnEvent,
    SidebarOnEventCallback,
    SidebarOnEventCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        SidebarOnEventCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: SIDEBAR_ON_EVENT_INVOKER,
    invoker_ty:     AzSidebarOnEventCallbackInvoker,
    thunk_fn:       az_sidebar_on_event_callback_thunk,
    setter_fn:      AzApp_setSidebarOnEventCallbackInvoker,
    from_handle_fn: AzSidebarOnEventCallback_createFromHostHandle,
    from_handle_byref_fn: AzSidebarOnEventCallback_createFromHostHandleByref,
    extra_args:     [ event: SidebarEvent ],
}

// ---------------------------------------------------------------------------
// The widget
// ---------------------------------------------------------------------------

/// Standard left sidebar widget with collapsible sections, a quick-access icon rail, and
/// status indicators (fields ordered by descending alignment for C-ABI layout checks).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct Sidebar {
    /// The slot above the rows (an account, a "New" button); in the rail it is dropped.
    pub header: OptionDom,
    /// Every action on the sidebar.
    pub on_event: OptionSidebarOnEvent,
    /// The sections, top to bottom.
    pub sections: SidebarSectionVec,
    /// The status indicators above the toggle (held to `MAX_STATUSES`): the app's data, the widget
    /// has none of its own.
    pub statuses: SidebarStatusVec,
    /// The tools (held to `MAX_TOOLS`).
    /// The rail draws the first `MAX_QUICK_ACTIONS` of its tools at the bottom, the last nearest to the thumb.
    /// The expanded sidebar draws the tools of its zone as a grid under the list.
    pub quick_access: SidebarQuickActionVec,
    /// The groups of the tools zone that are folded: bit n is the n-th group, counted from 0.
    /// 0 is every group open. Only a group with a title folds.
    pub closed_groups: u64,
    /// The landmark's accessible name.
    pub label: AzString,
    /// The help row's label; empty for no help row.
    pub help: AzString,
    /// The DOM id of the sidebar's root (`#id` in a selector, an e2e script finds it by it); empty
    /// for none.
    pub dom_id: AzString,
    /// The user area in the foot: who is signed in, the settings and "Sign out". Empty for none.
    pub user: SidebarUser,
    /// Widget theme this sidebar is pinned to, or `None` to follow the application theme.
    pub theme: OptionUiTheme,
    /// The state the app keeps and rebuilds with.
    pub state: SidebarState,
    /// What the sidebar is painted with.
    pub surface: SidebarSurface,
    /// One list of sections, or a stack of them.
    pub section_layout: SidebarSectionLayout,
    /// Desktop or phone: `Auto` asks the window.
    pub form: FormFactor,
    /// The expanded width on a desktop, px; 0 is the default (a phone's drawer is a share of the
    /// frame).
    pub expanded_width: f32,
    /// How wide the OS's window controls are at the window's left edge (macOS's traffic lights,
    /// 78 px); 0 where they are not there.
    pub controls_left: f32,
    /// How tall the band they sit in is (the title bar's height).
    pub controls_height: f32,
    /// Width of the enclosing frame in logical pixels (`0.0` if unspecified).
    ///
    /// When non-zero, phone drawers use an explicit pixel width so column width transitions
    /// animate smoothly instead of jumping.
    pub frame_width: f32,
    /// Whether the toggle's round includes the 16 px handle.
    pub handle_in_cycle: bool,
}

impl_option!(Sidebar, OptionSidebar, copy = false, [Debug, Clone]);

impl Sidebar {
    /// An empty sidebar in the rail state.
    ///
    /// # Returns
    ///
    /// A newly constructed `Sidebar` instance ready for configuration or use.
    #[must_use]
    pub const fn create() -> Self {
        Self {
            header: OptionDom::None,
            on_event: OptionSidebarOnEvent::None,
            sections: SidebarSectionVec::from_const_slice(&[]),
            statuses: SidebarStatusVec::from_const_slice(&[]),
            quick_access: SidebarQuickActionVec::from_const_slice(&[]),
            closed_groups: 0,
            label: AzString::from_const_str(DEFAULT_LABEL),
            help: AzString::from_const_str(""),
            dom_id: AzString::from_const_str(""),
            user: SidebarUser::create(AzString::from_const_str("")),
            theme: OptionUiTheme::None,
            state: SidebarState::Rail,
            surface: SidebarSurface::Theme,
            section_layout: SidebarSectionLayout::List,
            form: FormFactor::Auto,
            expanded_width: 0.0,
            controls_left: 0.0,
            controls_height: 0.0,
            frame_width: 0.0,
            handle_in_cycle: false,
        }
    }

    /// Appends a section.
    pub fn add_section(&mut self, section: SidebarSection) {
        let mut v = self.sections.clone().into_library_owned_vec();
        v.push(section);
        self.sections = SidebarSectionVec::from_vec(v);
    }

    /// [`Self::add_section`] for the builder chain.
    #[must_use]
    pub fn with_section(mut self, section: SidebarSection) -> Self {
        self.add_section(section);
        self
    }

    /// Replaces the sections.
    pub fn set_sections(&mut self, sections: SidebarSectionVec) {
        self.sections = sections;
    }

    /// [`Self::set_sections`] for the builder chain.
    #[must_use]
    pub fn with_sections(mut self, sections: SidebarSectionVec) -> Self {
        self.set_sections(sections);
        self
    }

    /// Appends a status indicator (a pie or a badge).
    pub fn add_status(&mut self, status: SidebarStatus) {
        let mut v = self.statuses.clone().into_library_owned_vec();
        v.push(status);
        self.statuses = SidebarStatusVec::from_vec(v);
    }

    /// [`Self::add_status`] for the builder chain.
    #[must_use]
    pub fn with_status(mut self, status: SidebarStatus) -> Self {
        self.add_status(status);
        self
    }

    /// Replaces the tools: the buttons of the rail and of the expanded sidebar's tools zone.
    pub fn set_quick_access(&mut self, quick_access: SidebarQuickActionVec) {
        self.quick_access = quick_access;
    }

    /// [`Self::set_quick_access`] for the builder chain.
    #[must_use]
    pub fn with_quick_access(mut self, quick_access: SidebarQuickActionVec) -> Self {
        self.set_quick_access(quick_access);
        self
    }

    /// Appends a tool (the last one added is the nearest to the thumb in the rail).
    pub fn add_quick_action(&mut self, action: SidebarQuickAction) {
        let mut v = self.quick_access.clone().into_library_owned_vec();
        v.push(action);
        self.quick_access = SidebarQuickActionVec::from_vec(v);
    }

    /// [`Self::add_quick_action`] for the builder chain.
    #[must_use]
    pub fn with_quick_action(mut self, action: SidebarQuickAction) -> Self {
        self.add_quick_action(action);
        self
    }

    /// The groups of the tools zone that are folded: bit n is the n-th group, counted from 0.
    pub const fn set_closed_groups(&mut self, closed_groups: u64) {
        self.closed_groups = closed_groups;
    }

    /// [`Self::set_closed_groups`] for the builder chain.
    #[must_use]
    pub const fn with_closed_groups(mut self, closed_groups: u64) -> Self {
        self.set_closed_groups(closed_groups);
        self
    }

    /// The state: expanded, the rail or the 16 px handle.
    pub const fn set_state(&mut self, state: SidebarState) {
        self.state = state;
    }

    /// [`Self::set_state`] for the builder chain.
    #[must_use]
    pub const fn with_state(mut self, state: SidebarState) -> Self {
        self.set_state(state);
        self
    }

    /// One list of sections, or a stack of them.
    pub const fn set_section_layout(&mut self, section_layout: SidebarSectionLayout) {
        self.section_layout = section_layout;
    }

    /// [`Self::set_section_layout`] for the builder chain.
    #[must_use]
    pub const fn with_section_layout(mut self, section_layout: SidebarSectionLayout) -> Self {
        self.set_section_layout(section_layout);
        self
    }

    /// What the sidebar is painted with.
    pub const fn set_surface(&mut self, surface: SidebarSurface) {
        self.surface = surface;
    }

    /// [`Self::set_surface`] for the builder chain.
    #[must_use]
    pub const fn with_surface(mut self, surface: SidebarSurface) -> Self {
        self.set_surface(surface);
        self
    }

    /// Desktop or phone: `Auto` (the default) asks the window.
    pub const fn set_form(&mut self, form: FormFactor) {
        self.form = form;
    }

    /// [`Self::set_form`] for the builder chain.
    #[must_use]
    pub const fn with_form(mut self, form: FormFactor) -> Self {
        self.set_form(form);
        self
    }

    /// The landmark's accessible name.
    pub fn set_label(&mut self, label: AzString) {
        self.label = label;
    }

    /// [`Self::set_label`] for the builder chain.
    #[must_use]
    pub fn with_label(mut self, label: AzString) -> Self {
        self.set_label(label);
        self
    }

    /// The slot above the rows.
    pub fn set_header(&mut self, header: Dom) {
        self.header = OptionDom::Some(header);
    }

    /// [`Self::set_header`] for the builder chain.
    #[must_use]
    pub fn with_header(mut self, header: Dom) -> Self {
        self.set_header(header);
        self
    }

    /// A help row at the foot, named `label`.
    pub fn set_help(&mut self, label: AzString) {
        self.help = label;
    }

    /// [`Self::set_help`] for the builder chain.
    #[must_use]
    pub fn with_help(mut self, label: AzString) -> Self {
        self.set_help(label);
        self
    }

    /// The user area in the foot: who is signed in, the settings and "Sign out".
    pub fn set_user(&mut self, user: SidebarUser) {
        self.user = user;
    }

    /// [`Self::set_user`] for the builder chain.
    #[must_use]
    pub fn with_user(mut self, user: SidebarUser) -> Self {
        self.set_user(user);
        self
    }

    /// The DOM id of the sidebar's root, so that a selector (`#mail-sidebar`) names it.
    pub fn set_dom_id(&mut self, dom_id: AzString) {
        self.dom_id = dom_id;
    }

    /// [`Self::set_dom_id`] for the builder chain.
    #[must_use]
    pub fn with_dom_id(mut self, dom_id: AzString) -> Self {
        self.set_dom_id(dom_id);
        self
    }

    /// The expanded width on a desktop, px (held to 160 .. 420; 0 is 240).
    pub const fn set_expanded_width(&mut self, width: f32) {
        self.expanded_width = width;
    }

    /// [`Self::set_expanded_width`] for the builder chain.
    #[must_use]
    pub const fn with_expanded_width(mut self, width: f32) -> Self {
        self.set_expanded_width(width);
        self
    }

    /// Reserves top-left space of `left` by `height` logical pixels for OS window controls
    /// (such as macOS traffic lights, 78 px wide) overhanging the 18 px rail.
    ///
    /// No space is reserved when `left` is `0.0` or on phone form factors.
    pub const fn set_window_controls(&mut self, left: f32, height: f32) {
        self.controls_left = left;
        self.controls_height = height;
    }

    /// [`Self::set_window_controls`] for the builder chain.
    #[must_use]
    pub const fn with_window_controls(mut self, left: f32, height: f32) -> Self {
        self.set_window_controls(left, height);
        self
    }

    /// Sets the enclosing frame width in logical pixels (such as `LayoutCallbackInfo::get_window_width`)
    /// so column width transitions animate smoothly.
    pub const fn set_frame_width(&mut self, width: f32) {
        self.frame_width = width;
    }

    /// [`Self::set_frame_width`] for the builder chain.
    #[must_use]
    pub const fn with_frame_width(mut self, width: f32) -> Self {
        self.set_frame_width(width);
        self
    }

    /// Whether the toggle's round is expanded, rail, handle, expanded.
    pub const fn set_handle_in_cycle(&mut self, handle: bool) {
        self.handle_in_cycle = handle;
    }

    /// [`Self::set_handle_in_cycle`] for the builder chain.
    #[must_use]
    pub const fn with_handle_in_cycle(mut self, handle: bool) -> Self {
        self.set_handle_in_cycle(handle);
        self
    }

    /// Pin the widget theme; unset, the sidebar follows the app theme.
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// [`Self::set_theme`] for the builder chain.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Every action on the sidebar.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_event` - Callback of type `SidebarOnEventCallback` invoked by `Sidebar::set_on_event` (`SidebarOnEventCallback` callback wrapper).
    pub fn set_on_event<C: Into<SidebarOnEventCallback>>(&mut self, data: RefAny, on_event: C) {
        self.on_event = OptionSidebarOnEvent::Some(SidebarOnEvent {
            refany: data,
            callback: on_event.into(),
        });
    }

    /// `set_on_event` for the builder chain.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_event` - Callback of type `SidebarOnEventCallback` invoked by `Sidebar::with_on_event` (`SidebarOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Sidebar` with `on event` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_event<C: Into<SidebarOnEventCallback>>(mut self, data: RefAny, on_event: C) -> Self {
        self.set_on_event(data, on_event);
        self
    }

    /// Replaces `self` with an empty sidebar and returns the original.
    #[must_use]
    pub const fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create();
        core::mem::swap(&mut s, self);
        s
    }

    /// How wide the column is in this state and form factor (what the frame lays the main view
    /// beside).
    #[must_use]
    pub fn column(&self) -> SidebarColumnWidth {
        column_width(self.state, self.form, self.expanded_width, self.controls_left)
    }

    /// Left padding in logical pixels needed by a title-bar tab row to clear OS window controls
    /// not covered by the sidebar (`TabsInTitlebar::left`).
    ///
    /// Returns the uncovered remainder for the 18 px rail or 16 px handle (for example 60 px for
    /// 78 px macOS traffic lights), or `0.0` when expanded or on phones.
    #[must_use]
    pub fn header_left_pad(&self) -> f32 {
        if self.form.is_phone() {
            return 0.0;
        }
        super::sidebar_layout::header_left_pad(self.controls_left, self.column().px)
    }

    /// How far the content below the tab row keeps from the side of a phone's window: `0.0`. A phone's closed sidebar
    /// is a bar at the foot, so nothing stands beside the content.
    #[must_use]
    pub const fn phone_content_inset(&self) -> f32 {
        0.0
    }

    /// Where this sidebar stands when it is closed: a strip beside the main view, or a phone's bar at the foot. `None` while it is
    /// expanded.
    pub(crate) fn closed(&self) -> Option<ClosedSidebar> {
        match self.state {
            SidebarState::Expanded => None,
            SidebarState::Rail | SidebarState::Handle => Some(ClosedSidebar::of(self.form)),
        }
    }

    /// The state the toggle asks for from the current one.
    #[must_use]
    pub const fn toggled_state(&self) -> SidebarState {
        self.state.toggled(self.handle_in_cycle)
    }

    /// The sidebar's DOM: the column, `height: 100%`, as wide as `column` says.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Sidebar::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        build(self)
    }
}

impl Default for Sidebar {
    fn default() -> Self {
        Self::create()
    }
}

impl From<Sidebar> for Dom {
    fn from(s: Sidebar) -> Self {
        s.dom()
    }
}

// ---------------------------------------------------------------------------
// The report's carriers
// ---------------------------------------------------------------------------

/// What a part carries: the app's callback and the event the part reports.
struct PartRef {
    on_event: OptionSidebarOnEvent,
    event: SidebarEvent,
}

const fn event(kind: SidebarEventKind, state: SidebarState) -> SidebarEvent {
    SidebarEvent {
        kind,
        index: 0,
        tag: 0,
        expand: false,
        state,
    }
}

/// Hands the part's event to the app.
fn report(data: &mut RefAny, info: CallbackInfo) -> Update {
    let Some(part) = data.downcast_ref::<PartRef>() else {
        return Update::DoNothing;
    };
    match part.on_event.as_ref() {
        Some(SidebarOnEvent { callback, refany }) => callback.invoke(refany.clone(), info, part.event),
        None => Update::DoNothing,
    }
}

extern "C" fn on_part_click(mut data: RefAny, info: CallbackInfo) -> Update {
    report(&mut data, info)
}

/// A click on a part inside a row (the disclosure triangle, a document's pie, its collaboration
/// icon) is that part's: the row under it must not also be chosen.
extern "C" fn on_inner_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    report(&mut data, info)
}

/// Items dragged over a row that takes them: the drag is accepted, so the drop reaches the row.
extern "C" fn on_row_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

/// A drop on a row: only that row's, not an ancestor's.
extern "C" fn on_row_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    report(&mut data, info)
}

/// The rail's tooltip: the name under the pointer.
struct Tip(AzString);

extern "C" fn on_tip_show(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(tip) = data.downcast_ref::<Tip>().map(|t| t.0.clone()) {
        let text = crate::widgets::said_by(&info, tip);
        info.show_tooltip(text);
    }
    Update::DoNothing
}

extern "C" fn on_tip_hide(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

/// What the rail's swipe handlers share: the app's callback, where the press began (window coordinates) and whether the drawer was
/// asked for already in this gesture.
struct SwipeRef {
    on_event: OptionSidebarOnEvent,
    edge: Edge,
    anchor: Option<(f32, f32)>,
    fired: bool,
}

extern "C" fn on_swipe_press(mut data: RefAny, info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<SwipeRef>() {
        s.anchor = window_point(&info);
        s.fired = false;
    }
    Update::DoNothing
}

/// A press anywhere in the window: near the edge the drawer comes from it begins a swipe.
extern "C" fn on_edge_press(mut data: RefAny, info: CallbackInfo) -> Update {
    let width = info.get_current_window_state().size.dimensions.width;
    let Some((x, y)) = window_point(&info) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = data.downcast_mut::<SwipeRef>().filter(|s| press_at_edge(s.edge, x, width)) {
        s.anchor = Some((x, y));
        s.fired = false;
    }
    Update::DoNothing
}

/// The swipe in flight moved: inward by the swipe's length it asks for the drawer (once). The press is a hover event of the rail,
/// the moves are window-level ones (see `build`): the pointer is over the main view by then, and a finger is delivered to the node
/// under it only.
fn swipe_moved(data: &mut RefAny, info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<SwipeRef>() else {
        return Update::DoNothing;
    };
    if s.fired {
        return Update::DoNothing;
    }
    let (Some((x0, y0)), Some((x, y))) = (s.anchor, window_point(&info)) else {
        return Update::DoNothing;
    };
    if !swipe_opens_at(s.edge, x - x0, y - y0) {
        return Update::DoNothing;
    }
    s.fired = true;
    match s.on_event.as_ref() {
        Some(SidebarOnEvent { callback, refany }) => {
            callback.invoke(refany.clone(), info, event(SidebarEventKind::StateChanged, SidebarState::Expanded))
        }
        None => Update::DoNothing,
    }
}

/// A move of the mouse counts only with the left button down: a press that ended outside the window
/// leaves its anchor behind.
extern "C" fn on_swipe_mouse_move(mut data: RefAny, info: CallbackInfo) -> Update {
    if !info.get_current_mouse_state().left_down {
        return Update::DoNothing;
    }
    swipe_moved(&mut data, info)
}

extern "C" fn on_swipe_touch_move(mut data: RefAny, info: CallbackInfo) -> Update {
    swipe_moved(&mut data, info)
}

extern "C" fn on_swipe_end(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<SwipeRef>() {
        s.anchor = None;
    }
    Update::DoNothing
}

/// Up / Down / Home / End move the keyboard stop between the rows (one Tab stop for the list,
/// APG "roving tabindex"); Right opens a row with children and Left closes it (macOS's
/// outline); Enter and Space are the engine's synthetic click.
extern "C" fn on_row_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(key) = roving::plain_key(&info.get_current_keyboard_state()) else {
        return Update::DoNothing;
    };
    let me = info.get_hit_node();
    let across = data.downcast_ref::<RowKeyRef>().is_some_and(|part| part.across);
    // Right / Left on a row with children: open or close it
    if !across && matches!(key, VirtualKeyCode::Left | VirtualKeyCode::Right) {
        let Some(part) = data.downcast_ref::<RowKeyRef>() else {
            return Update::DoNothing;
        };
        if !part.has_children {
            return Update::DoNothing;
        }
        let open = key == VirtualKeyCode::Right;
        if open == part.expanded {
            return Update::DoNothing;
        }
        let mut ev = part.event;
        ev.kind = SidebarEventKind::RowToggled;
        ev.expand = open;
        let on_event = part.on_event.clone();
        info.prevent_default();
        return match on_event.as_ref() {
            Some(SidebarOnEvent { callback, refany }) => callback.invoke(refany.clone(), info, ev),
            None => Update::DoNothing,
        };
    }
    let step = match key {
        VirtualKeyCode::Up | VirtualKeyCode::Left => roving::Step::Previous,
        VirtualKeyCode::Down | VirtualKeyCode::Right => roving::Step::Next,
        VirtualKeyCode::Home => roving::Step::First,
        VirtualKeyCode::End => roving::Step::Last,
        _ => return Update::DoNothing,
    };
    let Some(list) = info.get_parent(me) else {
        return Update::DoNothing;
    };
    let mut items = roving::items_of(&info, list, SIDEBAR_ROW_CLASS);
    items.extend(roving::items_of(&info, list, SIDEBAR_BUTTON_CLASS));
    let Some(current) = items.iter().position(|n| *n == me) else {
        return Update::DoNothing;
    };
    let Some(target) = roving::step_target(current, items.len(), step, false) else {
        return Update::DoNothing;
    };
    info.prevent_default();
    roving::move_stop(&mut info, &items, target);
    Update::DoNothing
}

/// What a row's key handler needs: the report of the row, whether it can open or close.
struct RowKeyRef {
    on_event: OptionSidebarOnEvent,
    event: SidebarEvent,
    has_children: bool,
    expanded: bool,
    /// Whether the buttons stand side by side (a phone's bar): Left and Right walk them then.
    across: bool,
}

// ---------------------------------------------------------------------------
// The build
// ---------------------------------------------------------------------------

/// A class list: `base`, then `extra` for each flag that holds.
fn classes(base: &'static str, extra: &[(bool, &'static str)]) -> IdOrClassVec {
    let mut v: Vec<IdOrClass> = Vec::with_capacity(1 + extra.len());
    v.push(IdOrClass::Class(AzString::from_const_str(base)));
    for (on, class) in extra {
        if *on {
            v.push(IdOrClass::Class(AzString::from_const_str(class)));
        }
    }
    IdOrClassVec::from_vec(v)
}

/// A node styled by `css` as ITS OWN style (a `:hover` block is a condition on the node itself,
/// never a rule that also paints the children under the pointer).
fn styled(mut dom: Dom, css: &str) -> Dom {
    dom.root.set_css(css);
    dom
}

/// A callback on `dom` for `filter`, handing `data` to `cb`.
fn on(dom: Dom, filter: EventFilter, data: RefAny, cb: extern "C" fn(RefAny, CallbackInfo) -> Update) -> Dom {
    dom.with_callbacks(
        alloc::vec![CoreCallbackData {
            event: filter,
            callback: CoreCallback {
                cb: cb as usize,
                ctx: OptionRefAny::None,
            },
            refany: data,
        }]
        .into(),
    )
}

/// Several callbacks on `dom`.
fn on_all(dom: Dom, list: Vec<CoreCallbackData>) -> Dom {
    dom.with_callbacks(list.into())
}

fn callback(
    filter: EventFilter,
    data: RefAny,
    cb: extern "C" fn(RefAny, CallbackInfo) -> Update,
) -> CoreCallbackData {
    CoreCallbackData {
        event: filter,
        callback: CoreCallback {
            cb: cb as usize,
            ctx: OptionRefAny::None,
        },
        refany: data,
    }
}

/// Everything one build of the sidebar shares.
struct Ctx {
    /// The edge of the window the sidebar stands at (`sidebar_edge`: the one place that decides it).
    edge: Edge,
    state: SidebarState,
    /// Whether this is the phone's form: the texts, glyphs and gaps of its drawer are larger than a desktop's
    /// (`PHONE_SCALE`).
    phone: bool,
    /// Whether the rows and the rail's slots are finger-sized: the phone's form, or any touch
    /// platform (a tablet at 600 dp and more is the desktop's form with fingers on it).
    touch: bool,
    look: &'static SurfaceLook,
    on_event: OptionSidebarOnEvent,
    /// Where the closed sidebar stands: a strip at the edge or a phone's bar at the foot.
    closed: ClosedSidebar,
    /// The rows the keyboard stops are on: one for the list, one for each open section of a stack.
    stops: Vec<usize>,
}

impl Ctx {
    /// The tab index of row `index`: one row of each list is a stop of the keyboard.
    fn tab_index(&self, index: usize) -> TabIndex {
        let stop = if self.stops.contains(&index) { index } else { usize::MAX };
        roving::item_tab_index(index, stop)
    }

    const fn row_h(&self) -> f32 {
        if self.touch {
            ROW_HEIGHT_PHONE
        } else {
            ROW_HEIGHT_DESKTOP
        }
    }

    /// `px` of the wireframe's drawing, in the size it has on this form: the same on a desktop,
    /// [`PHONE_SCALE`] times larger on a phone (a glyph, a text size, a gap; the touch floor of
    /// 48 does not go through here).
    fn u(&self, px: f32) -> f32 {
        if self.phone {
            (px * PHONE_SCALE).round()
        } else {
            px
        }
    }

    /// The room between the edge of a row of the drawer and its icon and text: the wireframe's 6 px at the phone's scale is 10;
    /// the drawer's rows are wider and lower than a desktop's (the owner, 2026-12-05).
    const fn row_pad(&self) -> f32 {
        if self.phone {
            10.0
        } else {
            8.0
        }
    }

    /// The margin at both sides of a row of the drawer.
    const fn row_margin(&self) -> f32 {
        if self.phone {
            4.0
        } else {
            6.0
        }
    }

    /// The width of the rail's column.
    const fn rail_w(&self) -> f32 {
        rail_width(self.touch)
    }

    /// The size of the glyphs of the rail.
    const fn rail_glyph(&self) -> f32 {
        rail_icon_px(self.touch)
    }

    /// The dot at the corner of an icon (a document's save state): the rail's and the row's.
    const fn dot_px(&self) -> f32 {
        if self.phone {
            STATE_DOT_PX_PHONE
        } else {
            STATE_DOT_PX
        }
    }

    /// The height of one slot of the rail.
    const fn slot_h(&self) -> f32 {
        if self.touch {
            RAIL_BUTTON_TOUCH
        } else {
            RAIL_BUTTON_DESKTOP
        }
    }

    fn part(&self, ev: SidebarEvent) -> RefAny {
        RefAny::new(PartRef {
            on_event: self.on_event.clone(),
            event: ev,
        })
    }
}

/// The icon `name` at `px` in a row, in `color` (a CSS colour, or empty for the ink it stands in). Its box is
/// `px + 2` wide in EM, so the box follows the glyph when the user's text size scales it (a px box would
/// leave the glyph overlapping its neighbours).
fn icon(name: &str, px: f32, color: &str) -> Dom {
    let em = (px + 2.0) / px;
    let css = if color.is_empty() {
        format!("font-size: {px}px; width: {em:.4}em; flex-shrink: 0; text-align: center;")
    } else {
        format!("font-size: {px}px; width: {em:.4}em; flex-shrink: 0; text-align: center; color: {color};")
    };
    styled(Dom::create_icon(AzString::from(name)), &css)
}

/// The icon `name` at `px` of the COLLAPSED RAIL, in `color` (empty: the color of its face, so that the face's states change it): chrome, a box of `px + 2` in px (the rail keeps its
/// width whatever the user's text size is).
fn rail_icon(name: &str, px: f32, color: &str) -> Dom {
    let css = if color.is_empty() {
        format!("font-size: {px}px; width: {}px; flex-shrink: 0; text-align: center; color: inherit;", px + 2.0)
    } else {
        format!("font-size: {px}px; width: {}px; flex-shrink: 0; text-align: center; color: {color};", px + 2.0)
    };
    styled(Dom::create_icon(AzString::from(name)), &css)
}

fn rgb_css(c: ColorU) -> String {
    format!("rgb({}, {}, {})", c.r, c.g, c.b)
}

/// The ink of a state dot: the theme's success, warning and danger colours, so that a theme and a dark mode decide the
/// exact colour; a plain state or work in progress is the accent.
const fn dot_ink(tone: PieTone) -> &'static str {
    match tone {
        PieTone::Good => "system:success",
        PieTone::Warning => "system:warning",
        PieTone::Danger => "system:danger",
        PieTone::Accent | PieTone::Busy => "system:accent",
    }
}

/// The mark inside a state dot, a shape for each tone so that the state does not rest on its colour alone: a check for settled, three
/// dots for waiting, an exclamation mark for what needs the user. A plain state or work in progress is a plain dot.
const fn dot_glyph(tone: PieTone) -> &'static str {
    match tone {
        PieTone::Good => "check",
        PieTone::Warning => "more_horiz",
        PieTone::Danger => "priority_high",
        PieTone::Accent | PieTone::Busy => "",
    }
}

/// The ink of the mark inside a state dot: dark on the warning's yellow, white on the others.
const fn dot_glyph_ink(tone: PieTone) -> &'static str {
    match tone {
        PieTone::Warning => "#1b1b1b",
        PieTone::Good | PieTone::Danger | PieTone::Accent | PieTone::Busy => "#ffffff",
    }
}

/// The state of a row as a mark, `ctx.dot_px()` wide: a dot in the colour of the tone with the tone's own shape inside it, or, while the
/// row is on its way (a fraction below one), a pie that shows how far. `corner` places it at the lower right of the box that holds it (the
/// corner of an icon); otherwise it stands where it is put. It has the state in words as its accessible name (the row's tooltip).
fn state_mark(ctx: &Ctx, row: &SidebarRow, corner: bool) -> Dom {
    let px = ctx.dot_px();
    let place = if corner { "position: absolute; right: -3px; bottom: -2px; " } else { "" };
    let name = AzString::from(row.rail_name());
    let info = AccessibilityInfo::named(name, AccessibilityRole::Graphic);
    if row.pie_fraction < 1.0 {
        let size = px + 3.0;
        return styled(
            Dom::create_div().with_child(disc_dom(size, row.pie_fraction, row.pie_tone)),
            &format!("{place}display: flex; align-items: center; justify-content: center; flex-shrink: 0; width: {size}px; height: {size}px;"),
        )
        .with_accessibility_info(info);
    }
    let glyph = dot_glyph(row.pie_tone);
    let mut dot = styled(
        Dom::create_div(),
        &format!(
            "{place}display: flex; align-items: center; justify-content: center; flex-shrink: 0; width: {px}px; height: {px}px; \
             border-radius: {}px; background: {};",
            px / 2.0,
            dot_ink(row.pie_tone)
        ),
    );
    if !glyph.is_empty() {
        dot = dot.with_child(icon(glyph, px - 2.0, dot_glyph_ink(row.pie_tone)));
    }
    dot.with_accessibility_info(info)
}

/// A long press on a state dot says the state in words, and it is the dot's: the row under it does not also open its menu.
extern "C" fn on_dot_press(data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    on_tip_show(data, info)
}

/// The callbacks of a state dot: its words under the pointer, and on a long press (a touch screen has no pointer to rest).
fn dot_tip_callbacks(name: &AzString) -> Vec<CoreCallbackData> {
    alloc::vec![
        callback(EventFilter::Hover(HoverEventFilter::MouseEnter), RefAny::new(Tip(name.clone())), on_tip_show),
        callback(EventFilter::Hover(HoverEventFilter::LongPress), RefAny::new(Tip(name.clone())), on_dot_press),
        callback(EventFilter::Hover(HoverEventFilter::MouseLeave), RefAny::new(()), on_tip_hide),
    ]
}

/// `icon` (a box `box_px` square) of a row that has a state, with the state as a small mark at the icon's own corner (green with a
/// check when it is settled, yellow with three dots while it waits, red with an exclamation mark when it needs the user, a pie while it
/// is on its way; [`SidebarRow::with_pie`]). A row without an icon has the mark alone in the box. The mark is the icon's, not a mark
/// beside the row: pointing at it, or pressing and holding it, says the state in words (`tip`, the row's tooltip).
fn icon_with_dot(ctx: &Ctx, icon: Option<Dom>, box_px: f32, row: &SidebarRow, tip: Option<&AzString>) -> Dom {
    let corner = icon.is_some();
    let mut parts: Vec<Dom> = Vec::with_capacity(2);
    parts.extend(icon);
    parts.push(state_mark(ctx, row, corner));
    let wrap = styled(
        Dom::create_div().with_children(DomVec::from_vec(parts)),
        &format!(
            "position: relative; display: flex; align-items: center; justify-content: center; flex-shrink: 0; \
             width: {box_px}px; height: {box_px}px;"
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_ROW_PIE_CLASS, &[]));
    match tip {
        Some(name) => on_all(wrap, dot_tip_callbacks(name)),
        None => wrap,
    }
}

/// For each row, whether its level has a row with a triangle: the rows of one depth below the same parent. The
/// others of that level keep the room of one, so that their icons line up; a level without any keeps none.
fn levels_with_a_triangle(rows: &[SidebarRow]) -> Vec<bool> {
    let mut level_of_row = Vec::with_capacity(rows.len());
    let mut has_triangle: Vec<bool> = Vec::new();
    // The level that is open at each depth, the innermost last.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for row in rows {
        let depth = row.depth.min(MAX_DEPTH);
        while open.last().is_some_and(|(at, _)| *at > depth) {
            open.pop();
        }
        if !open.last().is_some_and(|(at, _)| *at == depth) {
            // a level inside one with triangles keeps their room as well: a child steps in from its parent and never stands
            // further out than it
            let inherited = open.last().is_some_and(|(_, level)| has_triangle[*level]);
            open.push((depth, has_triangle.len()));
            has_triangle.push(inherited);
        }
        let level = open.last().map_or(0, |(_, level)| *level);
        has_triangle[level] |= row.has_children;
        level_of_row.push(level);
    }
    level_of_row.into_iter().map(|level| has_triangle[level]).collect()
}

/// One row of the expanded sidebar. `triangle_room`: its level has a row with a triangle
/// ([`levels_with_a_triangle`]).
fn row_dom(ctx: &Ctx, row: &SidebarRow, index: usize, triangle_room: bool) -> Dom {
    let h = ctx.row_h();
    let depth = row.depth.min(MAX_DEPTH);
    #[allow(clippy::cast_precision_loss)] // at most 12 levels
    let gap = if ctx.phone { 12.0 } else { 8.0 };
    let pad = ctx.row_pad() + depth as f32 * ctx.u(INDENT_PER_DEPTH);
    let (side, margin) = (ctx.row_pad(), ctx.row_margin());
    let mut css = format!(
        "display: flex; flex-direction: row; align-items: center; gap: {gap}px; box-sizing: border-box; \
         flex-shrink: 0; min-height: {h}px; margin: 1px {margin}px; padding: 0px {side}px 0px {pad}px; border-radius: 6px; \
         cursor: pointer; "
    );
    if row.selected {
        let _ = write!(
            css,
            "background: {sel}; font-weight: 600; :hover {{ background: {sel}; }} ",
            sel = ctx.look.selected
        );
    } else {
        let _ = write!(
            css,
            ":hover {{ background: {}; }} :active {{ background: {}; }} ",
            ctx.look.hover, ctx.look.hover
        );
    }
    css.push_str(":focus-visible { box-shadow: inset 0px 0px 0px 2px #4a8be8; }");

    let mut children: Vec<Dom> = Vec::with_capacity(5);
    let toggle_event = SidebarEvent {
        kind: SidebarEventKind::RowToggled,
        index,
        tag: row.tag,
        expand: !row.expanded,
        state: ctx.state,
    };
    // the triangle: a node of its own for a row with children, the room of one for a row without
    // (so the icons of a level line up)
    if row.has_children {
        let tri = icon(if row.expanded { "expand_more" } else { "chevron_right" }, ctx.u(16.0), "");
        let tri = styled(tri, &format!("opacity: 0.7; width: {}px; min-height: {h}px; display: flex; \
             align-items: center; justify-content: center; margin-left: -4px;", ctx.u(18.0)))
        .with_ids_and_classes(classes(SIDEBAR_DISCLOSURE_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo::named(
            AzString::tr(if row.expanded { "azul-sidebar-disclosure-collapse" } else { "azul-sidebar-disclosure-expand" }),
            AccessibilityRole::PushButton,
        ));
        children.push(on(
            tri,
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(toggle_event),
            on_inner_click,
        ));
    } else if triangle_room {
        let room = format!("width: {}px; flex-shrink: 0; margin-left: -4px;", ctx.u(18.0));
        children.push(
            styled(Dom::create_div(), &room).with_ids_and_classes(classes(SIDEBAR_DISCLOSURE_ROOM_CLASS, &[])),
        );
    }
    match row.mark {
        SidebarRowMark::None => {}
        SidebarRowMark::Unchecked | SidebarRowMark::Checked => {
            let name = if row.mark == SidebarRowMark::Checked {
                "check_box"
            } else {
                "check_box_outline_blank"
            };
            let tint = row.tint.as_ref().map_or_default(|c| rgb_css(*c));
            children.push(icon(name, ctx.u(18.0), &tint));
        }
    }
    if !row.icon.as_str().is_empty() {
        let tint = row.tint.as_ref().map_or_default(|c| rgb_css(*c));
        let color = if tint.is_empty() { String::from(ctx.look.quiet) } else { tint };
        let glyph = icon(row.icon.as_str(), ctx.u(18.0), &color);
        children.push(if row.has_pie() {
            // the state is a dot on the icon, with the state in words under the pointer and on a long press
            let name = AzString::from(row.rail_name());
            icon_with_dot(ctx, Some(glyph), ctx.u(18.0) + 2.0, row, Some(&name))
        } else {
            glyph
        });
    } else if row.has_pie() {
        // a row without an icon still has its state: the mark alone, in the room of an icon
        let name = AzString::from(row.rail_name());
        children.push(icon_with_dot(ctx, None, ctx.u(18.0) + 2.0, row, Some(&name)));
    }
    // a command row (`quiet`) says its label in the ink of the icons
    let label_ink = if row.quiet { format!(" color: {};", ctx.look.quiet) } else { String::new() };
    children.push(styled(
        widget_p_with_text(row.label.clone()),
        &format!("flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;{label_ink}"),
    ));
    if !row.badge.as_str().is_empty() {
        children.push(
            styled(
                widget_p_with_text(row.badge.clone()),
                &format!(
                    "flex-shrink: 0; margin: 0px; padding: 0px {}px; border-radius: {}px; font-size: {}px; \
                     line-height: {}px; color: {}; background: rgba(127, 127, 127, 0.22);",
                    ctx.u(7.0),
                    ctx.u(9.0),
                    ctx.u(11.0),
                    ctx.u(16.0),
                    ctx.look.quiet
                ),
            )
            .with_ids_and_classes(classes(SIDEBAR_BADGE_CLASS, &[])),
        );
    }

    // the row's own state, a glyph at its end (a cloud drive's, a worksheet's pen); a press on
    // it is the row's `RowStatusClicked`, and the row under it is not chosen
    if !row.status_icon.as_str().is_empty() {
        // the glyph is the button's picture: the button says it, once
        let glyph = icon(row.status_icon.as_str(), ctx.u(16.0), ctx.look.quiet)
            .with_ids_and_classes(classes(SIDEBAR_STATUS_ICON_CLASS, &[]))
            .with_accessibility_info(AccessibilityInfo::named(AzString::from(""), AccessibilityRole::Nothing));
        let cell = styled(
            Dom::create_div().with_child(glyph),
            &format!(
                "display: flex; align-items: center; justify-content: center; flex-shrink: 0; width: {s}px; \
                 height: {s}px; border-radius: 6px; cursor: pointer; :hover {{ background: {}; }} \
                 :focus-visible {{ box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
                ctx.look.hover,
                s = ctx.row_h()
            ),
        )
        .with_ids_and_classes(classes(SIDEBAR_STATUS_BUTTON_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo::named(
            row.status_tip.clone(),
            AccessibilityRole::PushButton,
        ))
        // the row that holds the list's Tab stop offers its button to the keyboard (Enter and Space are the engine's synthetic click)
        .with_tab_index(ctx.tab_index(index));
        children.push(on(
            cell,
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(row_event(ctx, SidebarEventKind::RowStatusClicked, row, index)),
            on_inner_click,
        ));
    }
    // an open document: its collaboration switch (its save state is the dot on its icon)
    if row.collab != SidebarCollab::None {
        let lit = row.collab == SidebarCollab::On;
        let button = styled(
            Dom::create_div().with_child(icon(
                if lit { "group" } else { "person_add" },
                ctx.u(18.0),
                if lit { "system:accent" } else { ctx.look.quiet },
            )),
            &format!(
                "display: flex; align-items: center; justify-content: center; flex-shrink: 0; width: {s}px; \
                 height: {s}px; border-radius: 6px; cursor: pointer; :hover {{ background: {}; }}",
                ctx.look.hover,
                s = ctx.u(28.0)
            ),
        )
        .with_ids_and_classes(classes(SIDEBAR_COLLAB_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(AzString::tr(if lit {
                "azul-sidebar-collaboration-on"
            } else {
                "azul-sidebar-collaboration-off"
            })),
            states: AccessibilityStateVec::from_vec(alloc::vec![if lit {
                AccessibilityState::CheckedTrue
            } else {
                AccessibilityState::CheckedFalse
            }]),
            ..Default::default()
        })
        .with_tab_index(TabIndex::NoKeyboardFocus);
        children.push(on(
            button,
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(SidebarEvent {
                kind: SidebarEventKind::RowCollabToggled,
                index,
                tag: row.tag,
                expand: !lit,
                state: ctx.state,
            }),
            on_inner_click,
        ));
    }

    let click = ctx.part(SidebarEvent {
        kind: SidebarEventKind::RowClicked,
        index,
        tag: row.tag,
        expand: false,
        state: ctx.state,
    });
    let press = ctx.part(SidebarEvent {
        kind: SidebarEventKind::RowLongPressed,
        index,
        tag: row.tag,
        expand: false,
        state: ctx.state,
    });
    let keys = RefAny::new(RowKeyRef {
        on_event: ctx.on_event.clone(),
        event: SidebarEvent {
            kind: SidebarEventKind::RowClicked,
            index,
            tag: row.tag,
            expand: false,
            state: ctx.state,
        },
        has_children: row.has_children,
        expanded: row.expanded,
        across: false,
    });
    let mut states: Vec<AccessibilityState> = roving::selection_states(row.selected).into_library_owned_vec();
    if row.has_children {
        states.push(if row.expanded { AccessibilityState::Expanded } else { AccessibilityState::Collapsed });
    }
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(classes(
            SIDEBAR_ROW_CLASS,
            &[(row.selected, SIDEBAR_SELECTED_CLASS)],
        ))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::OutlineItem,
            accessibility_name: azul_css::OptionString::Some(row.label.clone()),
            description: row_description(row),
            states: AccessibilityStateVec::from_vec(states),
            ..Default::default()
        })
        .with_tab_index(ctx.tab_index(index));
    let node = with_dom_id(node, &row.dom_id);
    let mut list = alloc::vec![
        callback(EventFilter::Hover(HoverEventFilter::Click), click, on_part_click),
        callback(EventFilter::Hover(HoverEventFilter::LongPress), press, on_part_click),
        callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), keys, on_row_key),
        callback(
            EventFilter::Hover(HoverEventFilter::RightMouseUp),
            ctx.part(row_event(ctx, SidebarEventKind::RowMenuRequested, row, index)),
            on_part_click,
        ),
    ];
    if row.accepts_drops {
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::DragOver),
            RefAny::new(()),
            on_row_drag_over,
        ));
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::Drop),
            ctx.part(row_event(ctx, SidebarEventKind::RowDropped, row, index)),
            on_row_drop,
        ));
    }
    on_all(node, list)
}

/// What a screen reader says after an expanded row's name: the row's tooltip, when it has one that says more than the label (an open
/// document's "Budget, Unsaved changes"). The name stays the label.
fn row_description(row: &SidebarRow) -> azul_css::OptionString {
    let tip = row.tooltip.as_str();
    if tip.is_empty() || tip == row.label.as_str() {
        azul_css::OptionString::None
    } else {
        azul_css::OptionString::Some(row.tooltip.clone())
    }
}

/// The event `kind` about row `row` at place `index`.
const fn row_event(ctx: &Ctx, kind: SidebarEventKind, row: &SidebarRow, index: usize) -> SidebarEvent {
    SidebarEvent {
        kind,
        index,
        tag: row.tag,
        expand: false,
        state: ctx.state,
    }
}

/// A section's title row.
fn section_dom(ctx: &Ctx, section: &SidebarSection, index: usize) -> Option<Dom> {
    if section.title.as_str().is_empty() {
        return None;
    }
    // a phone's drawer has 270 px and more for a title in capitals: a long one goes on in a second line there, a desktop's is cut
    let title_css = if ctx.phone {
        "flex-grow: 1; min-width: 0px; overflow: hidden; margin: 0px;"
    } else {
        "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;"
    };
    let mut css = format!(
        "display: flex; flex-direction: row; align-items: center; box-sizing: border-box; flex-shrink: 0; \
         min-height: {}px; margin: {}px {m}px 2px {m}px; padding: 0px {}px; font-size: {}px; font-weight: 700; \
         color: {}; @theme(flora) {{ text-transform: uppercase; letter-spacing: 0.08em; }}",
        if ctx.phone { 30.0 } else { 24.0 },
        if ctx.phone { 10.0 } else { 14.0 },
        ctx.row_pad(),
        if ctx.phone { 14.0 } else { 11.0 },
        ctx.look.quiet,
        m = ctx.row_margin()
    );
    let mut children: Vec<Dom> = alloc::vec![styled(widget_p_with_text(section.title.clone()), title_css)];
    let mut node;
    if section.collapsible {
        css.push_str(" cursor: pointer;");
        children.push(icon(if section.open { "expand_more" } else { "chevron_right" }, ctx.u(16.0), ""));
        node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
            .with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::PushButton,
                accessibility_name: azul_css::OptionString::Some(section.title.clone()),
                states: AccessibilityStateVec::from_vec(alloc::vec![if section.open {
                    AccessibilityState::Expanded
                } else {
                    AccessibilityState::Collapsed
                }]),
                ..Default::default()
            });
        node = on(
            node,
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(SidebarEvent {
                kind: SidebarEventKind::SectionToggled,
                index,
                tag: 0,
                expand: !section.open,
                state: ctx.state,
            }),
            on_part_click,
        );
    } else {
        node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css);
    }
    Some(node.with_ids_and_classes(classes(SIDEBAR_SECTION_CLASS, &[])))
}

/// The title of a stacked section: a button of the keyboard when it folds. Closed, it says which selected row is behind it.
fn pane_title(ctx: &Ctx, section: &SidebarSection, index: usize) -> Option<Dom> {
    if section.title.as_str().is_empty() {
        return None;
    }
    // a phone's drawer has 270 px and more for a title in capitals: a long one goes on in a second line there, a desktop's is cut
    let title_css = if ctx.phone {
        "flex-grow: 1; min-width: 0px; overflow: hidden; margin: 0px;"
    } else {
        "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;"
    };
    let mut css = format!(
        "display: flex; flex-direction: row; align-items: center; gap: 6px; box-sizing: border-box; flex-shrink: 0; \
         min-height: {}px; margin: {}px {m}px 2px {m}px; padding: 0px {}px; font-size: {}px; font-weight: 700; \
         border-radius: 6px; color: {}; @theme(flora) {{ text-transform: uppercase; letter-spacing: 0.08em; }}",
        if ctx.phone { 30.0 } else { 24.0 },
        PANE_TITLE_GAP_PX,
        ctx.row_pad(),
        if ctx.phone { 14.0 } else { 11.0 },
        ctx.look.quiet,
        m = ctx.row_margin()
    );
    let mut children: Vec<Dom> = alloc::vec![styled(widget_p_with_text(section.title.clone()), title_css)];
    // closed over the row the main view shows: the title wears the row's fill and says its name
    let current = section.hidden_selected();
    if let Some(row) = current {
        let _ = write!(css, " background: {};", ctx.look.selected);
        children.push(styled(
            widget_p_with_text(row.label.clone()),
            "flex-shrink: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px; \
             font-weight: 600; text-transform: none; letter-spacing: 0px;",
        ));
    }
    if !section.status_icon.as_str().is_empty() {
        children.push(
            icon(section.status_icon.as_str(), ctx.u(15.0), "")
                .with_ids_and_classes(classes(SIDEBAR_STATUS_ICON_CLASS, &[]))
                .with_accessibility_info(AccessibilityInfo::named(section.status_tip.clone(), AccessibilityRole::Graphic)),
        );
    }
    let title_classes = classes(SIDEBAR_SECTION_CLASS, &[(current.is_some(), SIDEBAR_SECTION_CURRENT_CLASS)]);
    if !section.collapsible {
        let node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css);
        return Some(with_dom_id(node.with_ids_and_classes(title_classes), &section.dom_id));
    }
    let _ = write!(
        css,
        " cursor: pointer; :hover {{ background: {}; }} :focus-visible {{ box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
        if current.is_some() { ctx.look.selected } else { ctx.look.hover }
    );
    children.push(icon(if section.open { "expand_more" } else { "chevron_right" }, ctx.u(16.0), ""));
    // what the title shows beside its name: the page that is in the closed section, and how the section stands
    let said: Vec<&str> =
        current.map(|row| row.label.as_str()).into_iter().chain(Some(section.status_tip.as_str()).filter(|tip| !tip.is_empty())).collect();
    let description =
        if said.is_empty() { azul_css::OptionString::None } else { azul_css::OptionString::Some(AzString::from(said.join(", "))) };
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(title_classes)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(section.title.clone()),
            description,
            states: AccessibilityStateVec::from_vec(alloc::vec![if section.open {
                AccessibilityState::Expanded
            } else {
                AccessibilityState::Collapsed
            }]),
            ..Default::default()
        })
        .with_tab_index(TabIndex::Auto);
    let node = on(
        with_dom_id(node, &section.dom_id),
        EventFilter::Hover(HoverEventFilter::Click),
        ctx.part(SidebarEvent {
            kind: SidebarEventKind::SectionToggled,
            index,
            tag: 0,
            expand: !section.open,
            state: ctx.state,
        }),
        on_part_click,
    );
    Some(node)
}

/// The rows the keyboard stops are on in a stack, by their places across all sections: in each open section the selected row, else the first.
fn stops_of_stack(sections: &[SidebarSection]) -> Vec<usize> {
    let mut stops = Vec::new();
    let mut first = 0usize;
    for section in sections {
        let rows = section.rows.as_ref();
        if section.shows_rows() && !rows.is_empty() {
            stops.push(first + rows.iter().position(|row| row.selected).unwrap_or(0));
        }
        first += rows.len();
    }
    stops
}

/// The rows of a section that shows them; `first` is the place of its first row across all sections.
fn section_rows(ctx: &Ctx, section: &SidebarSection, first: usize) -> Vec<Dom> {
    if !section.shows_rows() {
        return Vec::new();
    }
    let rooms = levels_with_a_triangle(section.rows.as_ref());
    section.rows.as_ref().iter().zip(rooms).enumerate().map(|(at, (row, room))| row_dom(ctx, row, first + at, room)).collect()
}

/// All sections in one list that scrolls as a whole.
fn list_dom(ctx: &Ctx, sections: &[SidebarSection], label: AzString) -> Dom {
    let mut list: Vec<Dom> = Vec::new();
    let mut first = 0usize;
    for (number, section) in sections.iter().enumerate() {
        list.extend(section_dom(ctx, section, number));
        list.extend(section_rows(ctx, section, first));
        first += section.rows.as_ref().len();
    }
    styled(
        Dom::create_div().with_children(DomVec::from_vec(list)),
        "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; width: 100%; overflow-y: auto; \
         scrollbar-width: none; padding: 4px 0px 8px 0px;",
    )
    .with_ids_and_classes(classes(SIDEBAR_LIST_CLASS, &[]))
    .with_accessibility_info(AccessibilityInfo::named(label, AccessibilityRole::Outline))
}

/// The sections as sidebars of their own, one above the other. The open ones share the height: each gets the same share, and what one
/// does not need goes to the others (a flex item that is held at the height of its rows). In a window too short for a title and
/// [`PANE_MIN_ROWS`] rows of each, the stack scrolls. In a phone's drawer nothing scrolls inside: the stack does, as one.
fn stack_dom(ctx: &Ctx, sections: &[SidebarSection], label: AzString) -> Dom {
    let mut panes: Vec<Dom> = Vec::new();
    let mut first = 0usize;
    for (number, section) in sections.iter().enumerate() {
        let rows = section_rows(ctx, section, first);
        first += section.rows.as_ref().len();
        let title = pane_title(ctx, section, number);
        if title.is_none() && rows.is_empty() {
            continue;
        }
        let head_h = if title.is_some() { PANE_TITLE_PX } else { 0.0 };
        #[allow(clippy::cast_precision_loss)] // held to `MAX_ROWS`
        let height = |count: usize| head_h + PANE_LIST_PAD_PX + count as f32 * (ctx.row_h() + 2.0);
        let mut css = String::from("display: flex; flex-direction: column; box-sizing: border-box; width: 100%;");
        if !panes.is_empty() {
            css.push_str(" border-top: 1px solid system:separator;");
        }
        if section.shows_rows() && !ctx.phone {
            // in rem: the rows grow with the system's text size, and so does what holds the pane
            let _ = write!(
                css,
                " flex: 1 1 0px; min-height: {}px; max-height: {}rem;",
                height(rows.len().min(PANE_MIN_ROWS)),
                (height(rows.len()) + 1.0) / 16.0
            );
        } else {
            css.push_str(" flex-shrink: 0;");
        }
        let name = if section.title.as_str().is_empty() { label.clone() } else { section.title.clone() };
        let scroll =
            if ctx.phone { "flex-shrink: 0;" } else { "flex: 1 1 0px; min-height: 0px; overflow-y: auto; scrollbar-width: none;" };
        let list = section.shows_rows().then(|| {
            styled(
                Dom::create_div().with_children(DomVec::from_vec(rows)),
                &format!("display: flex; flex-direction: column; width: 100%; padding: 4px 0px 8px 0px; {scroll}"),
            )
            .with_ids_and_classes(classes(SIDEBAR_LIST_CLASS, &[]))
            .with_accessibility_info(AccessibilityInfo::named(name, AccessibilityRole::Outline))
        });
        panes.push(
            styled(Dom::create_div().with_children(DomVec::from_vec(title.into_iter().chain(list).collect())), &css)
                .with_ids_and_classes(classes(SIDEBAR_PANE_CLASS, &[])),
        );
    }
    styled(
        Dom::create_div().with_children(DomVec::from_vec(panes)),
        "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; width: 100%; overflow-y: auto; scrollbar-width: none;",
    )
    .with_ids_and_classes(classes(SIDEBAR_STACK_CLASS, &[]))
    .with_accessibility_info(AccessibilityInfo::named(label, AccessibilityRole::Grouping))
}

/// The slop of one button of the rail: a transparent child of the button's face, the rail's width +
/// `RAIL_SLOP` wide and a whole slot tall, so a finger that lands beside the face still hits it.
/// It is the face's own descendant (a press on it is the face's, and so is `:hover`) and
/// it is positioned, so it lies over the main view beside the rail. It carries the face's cursor:
/// a node with no callback, cursor or state of its own is not in the hit test at all, and a press
/// on it would fall through to the main view under it.
fn slop(ctx: &Ctx) -> Dom {
    styled(
        Dom::create_div(),
        &format!(
            "position: absolute; {}: -1px; top: -3px; width: {}px; height: {}px; z-index: 1; cursor: pointer;",
            ctx.edge.offset(),
            ctx.rail_w() + RAIL_SLOP,
            ctx.slot_h()
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_SLOP_CLASS, &[]))
}

/// The face of a slot of the rail: the column's width less 2 px (one px of room before it and
/// the column's own hairline after it), a slot tall less its margins: 16 px in a desktop's 18 px
/// column.
fn face_css(ctx: &Ctx) -> String {
    format!(
        "display: flex; align-items: center; justify-content: center; box-sizing: border-box; flex-shrink: 0; \
         position: relative; width: {}px; height: {}px; margin: 3px 0px; {}: 1px; border-radius: 0px; \
         cursor: pointer; ",
        ctx.rail_w() - 2.0,
        ctx.slot_h() - 6.0,
        ctx.edge.margin_outer()
    )
}

/// The ink of a face of the rail: the secondary ink at rest, the active color while the face is lit (the shown document, a tool that is
/// on). The glyph inside takes the color of its face, so the states of [`face_states`] change it. The face has no tile and no bar.
fn ink_css(ctx: &Ctx, lit: bool) -> String {
    format!("color: {}; ", if lit { ctx.look.active } else { ctx.look.quiet })
}

/// The states of a face of the rail: under the pointer and with the keyboard on it the glyph takes the active color, pressed it takes it at
/// opacity 0.6. No background and no outline in any state.
fn face_states(ctx: &Ctx, css: &mut String) {
    let _ = write!(
        css,
        ":hover {{ color: {a}; }} :focus-visible {{ color: {a}; }} :active {{ color: {a}; opacity: 0.6; }}",
        a = ctx.look.active
    );
}

/// The tooltip callbacks of a rail button: its name, for the pointer on it and for the keyboard.
fn tip_callbacks(name: &AzString, long_press: bool) -> Vec<CoreCallbackData> {
    let mut list = alloc::vec![callback(
        EventFilter::Hover(HoverEventFilter::MouseEnter),
        RefAny::new(Tip(name.clone())),
        on_tip_show,
    )];
    if long_press {
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::LongPress),
            RefAny::new(Tip(name.clone())),
            on_tip_show,
        ));
    }
    list.push(callback(EventFilter::Hover(HoverEventFilter::MouseLeave), RefAny::new(()), on_tip_hide));
    list.push(callback(
        EventFilter::Focus(FocusEventFilter::FocusReceived),
        RefAny::new(Tip(name.clone())),
        on_tip_show,
    ));
    list.push(callback(EventFilter::Focus(FocusEventFilter::FocusLost), RefAny::new(()), on_tip_hide));
    list
}

/// One navigation button of the rail (a row with an icon).
fn rail_button(ctx: &Ctx, row: &SidebarRow, index: usize) -> Dom {
    let mut css = face_css(ctx);
    css.push_str(&ink_css(ctx, row.selected));
    face_states(ctx, &mut css);
    // the shown row is its icon in the active colour (a row with a colour of its own keeps it)
    let tint = row.tint.as_ref().map_or_default(|c| rgb_css(*c));
    let glyph = rail_icon(row.icon.as_str(), ctx.rail_glyph(), &tint);
    // a document's state is a small dot at the corner of its icon
    let glyph = if row.has_pie() {
        icon_with_dot(ctx, Some(glyph), ctx.rail_glyph() + 2.0, row, None)
    } else {
        glyph
    };
    page_button(ctx, row, index, alloc::vec![glyph, slop(ctx)], &css)
}

/// The button of a page (a row with an icon) in the closed sidebar, whatever it looks like: `face` in the style `css`, with its name,
/// its place in the keyboard's round and everything it reports.
fn page_button(ctx: &Ctx, row: &SidebarRow, index: usize, face: Vec<Dom>, css: &str) -> Dom {
    let name = AzString::from(row.rail_name());
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(face)), css)
    .with_ids_and_classes(classes(
        SIDEBAR_BUTTON_CLASS,
        &[(row.selected, SIDEBAR_SELECTED_CLASS)],
    ))
    .with_accessibility_info(AccessibilityInfo {
        role: AccessibilityRole::PushButton,
        accessibility_name: azul_css::OptionString::Some(name.clone()),
        states: roving::selection_states(row.selected),
        ..Default::default()
    })
    .with_tab_index(ctx.tab_index(index));
    let node = with_dom_id(node, &row.dom_id);
    let click = ctx.part(SidebarEvent {
        kind: SidebarEventKind::RowClicked,
        index,
        tag: row.tag,
        expand: false,
        state: ctx.state,
    });
    let keys = RefAny::new(RowKeyRef {
        on_event: ctx.on_event.clone(),
        event: SidebarEvent {
            kind: SidebarEventKind::RowClicked,
            index,
            tag: row.tag,
            expand: false,
            state: ctx.state,
        },
        has_children: false,
        expanded: false,
        across: ctx.closed.is_bar(),
    });
    let mut list = alloc::vec![callback(EventFilter::Hover(HoverEventFilter::Click), click, on_part_click)];
    list.extend(tip_callbacks(&name, true));
    list.push(callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), keys, on_row_key));
    // A right click asks the app for the row's menu; a row that takes drops listens to them.
    list.push(callback(
        EventFilter::Hover(HoverEventFilter::RightMouseUp),
        ctx.part(row_event(ctx, SidebarEventKind::RowMenuRequested, row, index)),
        on_part_click,
    ));
    if row.accepts_drops {
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::DragOver),
            RefAny::new(()),
            on_row_drag_over,
        ));
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::Drop),
            ctx.part(row_event(ctx, SidebarEventKind::RowDropped, row, index)),
            on_row_drop,
        ));
    }
    on_all(node, list)
}

/// One quick-access button of the rail: the app's own (font colour, bold, undo). A toggle is lit
/// while it is on, a swatch is a colour bar under the icon, a disabled button is dimmed and
/// reports nothing.
fn quick_button(ctx: &Ctx, action: &SidebarQuickAction, index: usize) -> Dom {
    let disabled = action.state == SidebarQuickState::Disabled;
    let on = action.state == SidebarQuickState::On;
    let mut css = face_css(ctx);
    css.push_str(&ink_css(ctx, on));
    if disabled {
        css.push_str("opacity: 0.4; cursor: default; ");
    } else {
        face_states(ctx, &mut css);
    }
    let mut face: Vec<Dom> = alloc::vec![rail_icon(action.icon.as_str(), ctx.rail_glyph(), "")];
    if let Some(c) = action.swatch.as_ref() {
        face.push(styled(
            Dom::create_div(),
            &format!(
                "position: absolute; left: 3px; right: 3px; bottom: 3px; height: 3px; border-radius: 1px; \
                 background: {};",
                rgb_css(*c)
            ),
        ));
    }
    if !disabled {
        face.push(slop(ctx));
    }
    rail_tool(ctx, action, index, face, &css)
}

/// The button of a tool in the closed sidebar, whatever it looks like: `face` in the style `css`, with its name, its state and what it
/// reports (a disabled one reports nothing).
fn rail_tool(ctx: &Ctx, action: &SidebarQuickAction, index: usize, face: Vec<Dom>, css: &str) -> Dom {
    let disabled = action.state == SidebarQuickState::Disabled;
    let on = action.state == SidebarQuickState::On;
    let name = action.label.clone();
    let states = match action.state {
        SidebarQuickState::On => alloc::vec![AccessibilityState::CheckedTrue],
        SidebarQuickState::Off => alloc::vec![AccessibilityState::CheckedFalse],
        SidebarQuickState::Disabled => alloc::vec![AccessibilityState::Unavailable],
        SidebarQuickState::Plain => Vec::new(),
    };
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(face)), css)
        .with_ids_and_classes(classes(
            SIDEBAR_QUICK_BUTTON_CLASS,
            &[(on, SIDEBAR_SELECTED_CLASS)],
        ))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(name.clone()),
            states: AccessibilityStateVec::from_vec(states),
            ..Default::default()
        })
        .with_tab_index(if disabled { TabIndex::NoKeyboardFocus } else { TabIndex::Auto });
    let mut list = Vec::new();
    if !disabled {
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(SidebarEvent {
                kind: SidebarEventKind::QuickAction,
                index,
                tag: action.tag,
                expand: action.state == SidebarQuickState::Off,
                state: ctx.state,
            }),
            on_part_click,
        ));
    }
    list.extend(tip_callbacks(&name, !disabled));
    on_all(node, list)
}

/// The size of a tool button of the tools zone, and of the glyph in it.
const fn tool_sizes(ctx: &Ctx) -> (f32, f32) {
    if ctx.touch {
        (TOOL_BUTTON_PHONE, TOOL_GLYPH_PHONE)
    } else {
        (TOOL_BUTTON_DESKTOP, TOOL_GLYPH_DESKTOP)
    }
}

/// One tool of the tools zone: a square button with the tool's glyph.
/// A toggle is lit while it is on. A swatch is a colour bar under the glyph.
/// A disabled tool is dimmed and reports nothing.
/// Its event is the rail button's: `QuickAction`, with the index in the app's list.
fn tool_button(ctx: &Ctx, action: &SidebarQuickAction, index: usize) -> Dom {
    let disabled = action.state == SidebarQuickState::Disabled;
    let on = action.state == SidebarQuickState::On;
    let (side, glyph) = tool_sizes(ctx);
    let mut css = format!(
        "display: flex; align-items: center; justify-content: center; box-sizing: border-box; flex-shrink: 0; \
         position: relative; width: {side}px; height: {side}px; margin: 2px; border-radius: 0px; cursor: pointer; "
    );
    css.push_str(&ink_css(ctx, on));
    if disabled {
        css.push_str("opacity: 0.4; cursor: default; ");
    } else {
        face_states(ctx, &mut css);
    }
    let mut face: Vec<Dom> = alloc::vec![rail_icon(action.icon.as_str(), glyph, "")];
    if let Some(c) = action.swatch.as_ref() {
        face.push(styled(
            Dom::create_div(),
            &format!(
                "position: absolute; left: 4px; right: 4px; bottom: 4px; height: 3px; border-radius: 1px; \
                 background: {};",
                rgb_css(*c)
            ),
        ));
    }
    let name = action.label.clone();
    let states = match action.state {
        SidebarQuickState::On => alloc::vec![AccessibilityState::CheckedTrue],
        SidebarQuickState::Off => alloc::vec![AccessibilityState::CheckedFalse],
        SidebarQuickState::Disabled => alloc::vec![AccessibilityState::Unavailable],
        SidebarQuickState::Plain => Vec::new(),
    };
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(face)), &css)
        .with_ids_and_classes(classes(SIDEBAR_TOOL_BUTTON_CLASS, &[(on, SIDEBAR_SELECTED_CLASS)]))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(name.clone()),
            states: AccessibilityStateVec::from_vec(states),
            ..Default::default()
        })
        .with_tab_index(if disabled { TabIndex::NoKeyboardFocus } else { TabIndex::Auto });
    let mut list = Vec::new();
    if !disabled {
        list.push(callback(
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(SidebarEvent {
                kind: SidebarEventKind::QuickAction,
                index,
                tag: action.tag,
                expand: action.state == SidebarQuickState::Off,
                state: ctx.state,
            }),
            on_part_click,
        ));
    }
    list.extend(tip_callbacks(&name, !disabled));
    on_all(node, list)
}

/// The title row of a group of tools: a button that folds the group.
/// It is as tall as a row of the drawer, whether the group is open or not.
fn tool_group_title(ctx: &Ctx, title: &str, ordinal: usize, first_tag: usize, open: bool) -> Dom {
    let css = format!(
        "display: flex; flex-direction: row; align-items: center; box-sizing: border-box; flex-shrink: 0; \
         min-height: {}px; margin: 0px 2px; padding: 0px {}px; font-size: {}px; font-weight: 700; color: {}; cursor: pointer; \
         border-radius: 6px; :hover {{ background: {}; }} \
         @theme(flora) {{ text-transform: uppercase; letter-spacing: 0.08em; }}",
        ctx.row_h(),
        ctx.row_pad(),
        ctx.u(11.0),
        ctx.look.quiet,
        ctx.look.hover
    );
    let children = alloc::vec![
        styled(
            widget_p_with_text(AzString::from(title)),
            "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;"
        ),
        icon(if open { "expand_more" } else { "chevron_right" }, ctx.u(16.0), ""),
    ];
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(classes(SIDEBAR_TOOLS_TITLE_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(AzString::from(title)),
            states: AccessibilityStateVec::from_vec(alloc::vec![if open {
                AccessibilityState::Expanded
            } else {
                AccessibilityState::Collapsed
            }]),
            ..Default::default()
        })
        .with_tab_index(TabIndex::Auto);
    on(
        node,
        EventFilter::Hover(HoverEventFilter::Click),
        ctx.part(SidebarEvent {
            kind: SidebarEventKind::ToolGroupToggled,
            index: ordinal,
            tag: first_tag,
            expand: !open,
            state: ctx.state,
        }),
        on_part_click,
    )
}

/// Whether the group with this ordinal is folded: bit `ordinal` of `closed`.
/// A group past the 64th is never folded.
const fn group_closed(closed: u64, ordinal: usize) -> bool {
    ordinal < 64 && (closed >> ordinal) & 1 == 1
}

/// The tools zone of the expanded sidebar and the drawer, between the list and the foot.
/// The tools are a grid of buttons, each group under its title.
/// A group with a title folds when its title is pressed, as `closed` says: bit n is the n-th group, counted from 0.
/// The zone takes at most [`TOOLS_MAX_SHARE`] of the column's height and scrolls inside itself beyond it.
fn tools_zone(ctx: &Ctx, tools: &[(usize, &SidebarQuickAction)], closed: u64) -> Dom {
    let mut groups: Vec<Dom> = Vec::new();
    let mut run: Vec<Dom> = Vec::new();
    let mut title: &str = "";
    let mut first_tag = 0usize;
    let mut ordinal = 0usize;
    let mut started = false;
    let close = |groups: &mut Vec<Dom>, run: &mut Vec<Dom>, title: &str, ordinal: usize, first_tag: usize| {
        if run.is_empty() {
            return;
        }
        let open = title.is_empty() || !group_closed(closed, ordinal);
        if !title.is_empty() {
            groups.push(tool_group_title(ctx, title, ordinal, first_tag, open));
        }
        let buttons = core::mem::take(run);
        if open {
            groups.push(styled(
                Dom::create_div().with_children(DomVec::from_vec(buttons)),
                "display: flex; flex-direction: row; flex-wrap: wrap; flex-shrink: 0; align-items: center;",
            ));
        }
    };
    for &(index, tool) in tools {
        if started && tool.group.as_str() != title {
            close(&mut groups, &mut run, title, ordinal, first_tag);
            ordinal += 1;
        }
        if !started || run.is_empty() {
            title = tool.group.as_str();
            first_tag = tool.tag;
            started = true;
        }
        run.push(tool_button(ctx, tool, index));
    }
    close(&mut groups, &mut run, title, ordinal, first_tag);
    styled(
        Dom::create_div().with_children(DomVec::from_vec(groups)),
        &format!(
            "display: flex; flex-direction: column; flex-shrink: 0; box-sizing: border-box; width: 100%; \
             max-height: {}%; overflow-y: auto; scrollbar-width: none; padding: 2px {}px 6px {}px;",
            TOOLS_MAX_SHARE * 100.0,
            ctx.row_margin(),
            ctx.row_margin()
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_TOOLS_CLASS, &[]))
    .with_accessibility_info(AccessibilityInfo::named(AzString::tr("azul-sidebar-tools"), AccessibilityRole::Toolbar))
}

/// A hairline across the column (between the sections of the rail, over the foot).
fn rule(width_css: &str) -> Dom {
    styled(
        Dom::create_div(),
        &format!(
            "flex-shrink: 0; height: 1px; margin: 6px auto; {width_css} background: system:separator; opacity: 0.7;"
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_RULE_CLASS, &[]))
}

/// The popover of a status: the app's own content, or a title and a line.
fn popover_content(status: &SidebarStatus) -> Dom {
    if let Some(dom) = status.popover.as_ref() {
        return dom.clone();
    }
    // the heading is the dialog's own title (`status_dom`: it names the popover for assistive technology too), the
    // content is the line of detail
    let mut lines: Vec<Dom> = Vec::new();
    if !status.detail.as_str().is_empty() {
        lines.push(styled(
            widget_p_with_text(status.detail.clone()),
            "margin: 0px; opacity: 0.8;",
        ));
    }
    styled(
        Dom::create_div().with_children(DomVec::from_vec(lines)),
        "display: flex; flex-direction: column; gap: 4px; box-sizing: border-box; padding: 10px 12px; \
         min-width: 160px; max-width: 280px;",
    )
    .with_ids_and_classes(classes(SIDEBAR_POPOVER_CLASS, &[]))
}

/// The ground and the ink of a badge in `tone`.
const fn tone_ink(tone: PieTone) -> (&'static str, &'static str) {
    match tone {
        PieTone::Accent | PieTone::Busy => ("system:accent", "#ffffff"),
        PieTone::Good => ("#2e9e5b", "#ffffff"),
        PieTone::Warning => ("#e8a317", "#1b1b1b"),
        PieTone::Danger => ("system:danger", "#ffffff"),
    }
}

/// A badge `px` tall: the first three characters of `text` in a pill of `tone`'s colour; no text
/// is a dot.
fn badge_dom(text: &str, tone: PieTone, px: f32) -> Dom {
    let (ground, ink) = tone_ink(tone);
    let shown: String = text.chars().take(3).collect();
    if shown.is_empty() {
        let d = (px * 0.6).round().max(6.0);
        return styled(
            Dom::create_div(),
            &format!(
                "flex-shrink: 0; width: {d}px; height: {d}px; border-radius: {}px; background: {ground};",
                d / 2.0
            ),
        )
        .with_ids_and_classes(classes(SIDEBAR_STATUS_BADGE_CLASS, &[]));
    }
    let font = (px * 0.62).round().max(8.0);
    styled(
        Dom::create_div().with_child(styled(
            widget_p_with_text(AzString::from(shown)),
            "margin: 0px; line-height: 1px;",
        )),
        &format!(
            "display: flex; align-items: center; justify-content: center; box-sizing: border-box; flex-shrink: 0; \
             height: {px}px; min-width: {px}px; padding: 0px 3px; border-radius: {}px; background: {ground}; \
             color: {ink}; font-size: {font}px; font-weight: 700;",
            px / 2.0
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_STATUS_BADGE_CLASS, &[]))
}

/// One status: a pie or a badge in a button (the rail) or in a row with its label and text
/// (expanded), and the popover a click opens.
fn status_dom(ctx: &Ctx, status: &SidebarStatus, expanded: bool, theme: OptionUiTheme) -> Dom {
    let spoken = status.spoken();
    let badge = status.shape == SidebarStatusShape::Badge;
    let mark_px = if expanded { STATUS_PIE_PX } else { rail_status_px(ctx.touch) };
    let mark = if badge {
        badge_dom(status.text.as_str(), status.tone, mark_px)
    } else {
        disc_dom(mark_px, status.fraction, status.tone)
    };
    let mut css = if expanded {
        let h = ctx.row_h();
        format!(
            "display: flex; flex-direction: row; align-items: center; gap: {g}px; box-sizing: border-box; \
             flex-shrink: 0; min-height: {h}px; margin: 1px {m}px; padding: 0px {p}px; border-radius: 6px; cursor: pointer; \
             width: calc(100% - {}px); ",
            2.0 * ctx.row_margin(),
            g = if ctx.phone { 12.0 } else { 8.0 },
            m = ctx.row_margin(),
            p = ctx.row_pad()
        )
    } else {
        face_css(ctx)
    };
    let _ = write!(
        css,
        ":hover {{ background: {}; }} :active {{ background: {}; }} :focus-visible {{ box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
        ctx.look.hover, ctx.look.hover
    );
    let mut children: Vec<Dom> = alloc::vec![if expanded { styled(mark, "margin: 0px 2px;") } else { mark }];
    if expanded {
        // the label has its natural width first; the text takes what is left and gives way with an ellipsis
        children.push(styled(
            widget_p_with_text(status.label.clone()),
            "flex-grow: 1; flex-shrink: 0; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; \
             margin: 0px;",
        ));
        if !badge && !status.text.as_str().is_empty() {
            children.push(styled(
                widget_p_with_text(status.text.clone()),
                &format!(
                    "flex-shrink: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; \
                     margin: 0px; font-size: {}px; color: {};",
                    ctx.u(12.0),
                    ctx.look.quiet
                ),
            ));
        }
    } else {
        children.push(slop(ctx));
    }
    let invoker = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(classes(SIDEBAR_STATUS_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo::named(spoken.clone(), AccessibilityRole::PushButton))
        .with_tab_index(TabIndex::Auto);
    let invoker = if expanded {
        invoker
    } else {
        on_all(invoker, tip_callbacks(&AzString::from(spoken.as_str()), false))
    };
    let mut dialog = Dialog::create(popover_content(status))
        .with_title(AzString::from(spoken.as_str()))
        .with_invoker(invoker)
        .with_modal(false)
        .with_anchor(TransientAnchor::Right)
        .with_closed_by(DialogClosedBy::Any)
        .with_close_button(false);
    if let Some(t) = theme.into_option() {
        dialog = dialog.with_theme(t);
    }
    // the dialog's wrapper stands in the column like its invoker would
    let mut popover = dialog.dom();
    if expanded {
        // The dialog's wrapper and its invoker are INLINE blocks (they shrink to fit); the row asks for the column's
        // width in percent, which a shrink-to-fit parent cannot give, so the row took its content's width: its label
        // (clipped, so no content width of its own) collapsed to a dot and a long text ran out of the column. As
        // blocks they are as wide as the column.
        popover.root.set_css(STATUS_BLOCK_CSS);
        if let Some(invoker) = popover.children.as_mut().first_mut() {
            invoker.root.set_css(STATUS_BLOCK_CSS);
        }
    }
    styled(
        Dom::create_div().with_child(popover),
        "display: flex; justify-content: flex-start; width: 100%; flex-shrink: 0;",
    )
}

/// What turns the dialog's inline-block wrapper and invoker into blocks as wide as the column.
const STATUS_BLOCK_CSS: &str = "display: block; width: 100%;";

/// A button of the rail's foot (help, the toggle): an icon in a face with its slop, its label a
/// tooltip.
fn rail_foot_button(ctx: &Ctx, icon_name: &str, name: AzString, class: &'static str, ev: SidebarEvent) -> Dom {
    let mut css = face_css(ctx);
    css.push_str(&ink_css(ctx, false));
    face_states(ctx, &mut css);
    let face: Vec<Dom> = alloc::vec![rail_icon(icon_name, ctx.rail_glyph(), ""), slop(ctx)];
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(face)), &css)
        .with_ids_and_classes(classes(class, &[]))
        .with_accessibility_info(AccessibilityInfo::named(name.clone(), AccessibilityRole::PushButton))
        .with_tab_index(TabIndex::Auto);
    let mut list = alloc::vec![callback(EventFilter::Hover(HoverEventFilter::Click), ctx.part(ev), on_part_click)];
    list.extend(tip_callbacks(&name, false));
    on_all(node, list)
}

/// A row of the expanded sidebar's foot (help, the toggle).
fn foot_row(ctx: &Ctx, icon_name: &str, name: AzString, class: &'static str, ev: SidebarEvent) -> Dom {
    let h = ctx.row_h();
    let mut css = format!(
        "display: flex; flex-direction: row; align-items: center; gap: {g}px; box-sizing: border-box; \
         flex-shrink: 0; min-height: {h}px; margin: 1px {m}px; padding: 0px {p}px; border-radius: 6px; cursor: pointer; \
         width: calc(100% - {}px); ",
        2.0 * ctx.row_margin(),
        g = if ctx.phone { 12.0 } else { 8.0 },
        m = ctx.row_margin(),
        p = ctx.row_pad()
    );
    let _ = write!(
        css,
        ":hover {{ background: {}; }} :active {{ background: {}; }} :focus-visible {{ box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
        ctx.look.hover, ctx.look.hover
    );
    let children: Vec<Dom> = alloc::vec![
        icon(icon_name, ctx.u(18.0), ctx.look.quiet),
        styled(
            widget_p_with_text(name.clone()),
            "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;",
        ),
    ];
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(classes(class, &[]))
        .with_accessibility_info(AccessibilityInfo::named(name, AccessibilityRole::PushButton))
        .with_tab_index(TabIndex::Auto);
    on(node, EventFilter::Hover(HoverEventFilter::Click), ctx.part(ev), on_part_click)
}

/// One icon button of the user area (settings, sign out): its words are its tooltip and its accessible name.
fn user_button(ctx: &Ctx, icon_name: &str, name: &AzString, class: &'static str, kind: SidebarEventKind) -> Dom {
    let css = format!(
        "display: flex; align-items: center; justify-content: center; flex-shrink: 0; width: {s}px; height: {s}px; \
         border-radius: 6px; cursor: pointer; :hover {{ background: {h}; }} :active {{ background: {h}; }} \
         :focus-visible {{ box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
        s = ctx.row_h(),
        h = ctx.look.hover
    );
    let node = styled(Dom::create_div().with_child(icon(icon_name, ctx.u(16.0), ctx.look.quiet)), &css)
        .with_ids_and_classes(classes(class, &[]))
        .with_accessibility_info(AccessibilityInfo::named(name.clone(), AccessibilityRole::PushButton))
        .with_tab_index(TabIndex::Auto);
    let mut list =
        alloc::vec![callback(EventFilter::Hover(HoverEventFilter::Click), ctx.part(event(kind, ctx.state)), on_part_click)];
    list.extend(tip_callbacks(name, false));
    on_all(node, list)
}

/// The user area of the expanded sidebar's foot: the account's icon and its label, then the settings and the sign-out as
/// icon buttons at the row's end. The label is text and no button; a button is an icon and no text.
fn user_row(ctx: &Ctx, user: &SidebarUser) -> Dom {
    let css = format!(
        "display: flex; flex-direction: row; align-items: center; gap: {g}px; box-sizing: border-box; \
         flex-shrink: 0; min-height: {h}px; margin: 1px {m}px; padding: 0px 0px 0px {p}px; width: calc(100% - {w}px);",
        g = if ctx.phone { 12.0 } else { 8.0 },
        h = ctx.row_h(),
        m = ctx.row_margin(),
        p = ctx.row_pad(),
        w = 2.0 * ctx.row_margin()
    );
    let mut children: Vec<Dom> = alloc::vec![
        icon(user.icon_name(), ctx.u(18.0), ctx.look.quiet),
        styled(
            widget_p_with_text(user.label.clone()),
            "flex-grow: 1; min-width: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; margin: 0px;",
        ),
    ];
    if !user.settings.as_str().is_empty() {
        children.push(user_button(
            ctx,
            "settings",
            &user.settings,
            SIDEBAR_USER_SETTINGS_CLASS,
            SidebarEventKind::UserSettingsClicked,
        ));
    }
    if !user.sign_out.as_str().is_empty() {
        children.push(user_button(
            ctx,
            "logout",
            &user.sign_out,
            SIDEBAR_USER_SIGN_OUT_CLASS,
            SidebarEventKind::UserSignOutClicked,
        ));
    }
    styled(Dom::create_div().with_children(DomVec::from_vec(children)), &css)
        .with_ids_and_classes(classes(SIDEBAR_USER_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo::named(user.label.clone(), AccessibilityRole::Grouping))
}

/// The name of the rail's account button: the account's label, or the words of its first button.
fn user_name(user: &SidebarUser) -> AzString {
    [&user.label, &user.settings, &user.sign_out]
        .into_iter()
        .find(|words| !words.as_str().is_empty())
        .cloned()
        .unwrap_or_else(|| AzString::from_const_str(""))
}

/// The width declarations of an expanded desktop sidebar whose width the app did not choose: [`EXPANDED_WIDTH_DEFAULT_REM`] rem, never
/// less than its width in px at the default text size and never more than [`EXPANDED_WIDTH_MAX_PERCENT`] of the frame (the page keeps
/// its room at a large text size; in a frame so narrow that the share is less than the minimum, the minimum wins).
fn default_width_css(col: SidebarColumnWidth) -> String {
    format!(
        "width: {EXPANDED_WIDTH_DEFAULT_REM}rem; min-width: {}px; max-width: {EXPANDED_WIDTH_MAX_PERCENT}%;",
        col.px
    )
}

/// The width declarations of a column.
fn width_css(col: SidebarColumnWidth) -> String {
    if col.percent > 0.0 {
        if col.max_px > 0.0 {
            format!("width: {}%; max-width: {}px;", col.percent, col.max_px)
        } else {
            format!("width: {}%;", col.percent)
        }
    } else {
        format!("width: {}px;", col.px)
    }
}

/// The tools held to [`MAX_TOOLS`] (with one diagnostic).
fn limited_tools(mut tools: Vec<SidebarQuickAction>) -> Vec<SidebarQuickAction> {
    if tools.len() > MAX_TOOLS {
        let extra = tools.len() - MAX_TOOLS;
        tools.truncate(MAX_TOOLS);
        azul_core::diagnostics::emit_once(0x51de_ba03, || {
            format!("Sidebar: {extra} tool(s) past the limit of {MAX_TOOLS} were dropped")
        });
    }
    tools
}

/// The tools the rail shows, held to [`MAX_QUICK_ACTIONS`] with one diagnostic.
/// Each comes with its place in the list the app gave, which is the index of its event.
fn rail_tools(tools: &[SidebarQuickAction]) -> Vec<(usize, &SidebarQuickAction)> {
    let mut shown: Vec<(usize, &SidebarQuickAction)> = tools.iter().enumerate().filter(|(_, t)| t.place.in_rail()).collect();
    if shown.len() > MAX_QUICK_ACTIONS {
        let extra = shown.len() - MAX_QUICK_ACTIONS;
        shown.truncate(MAX_QUICK_ACTIONS);
        azul_core::diagnostics::emit_once(0x51de_ba04, || {
            format!("Sidebar: {extra} tool(s) past the rail's limit of {MAX_QUICK_ACTIONS} were left out of the rail")
        });
    }
    shown
}

/// The tools the tools zone shows, each with its place in the list the app gave.
fn zone_tools(tools: &[SidebarQuickAction]) -> Vec<(usize, &SidebarQuickAction)> {
    tools.iter().enumerate().filter(|(_, t)| t.place.in_zone()).collect()
}

/// The tools a phone's bar shows: the last ones of the rail's (the app puts the most used one last).
fn bar_tools(tools: &[SidebarQuickAction], shares: BarSplit) -> Vec<(usize, &SidebarQuickAction)> {
    let mut shown = rail_tools(tools);
    let left_out = shown.len().saturating_sub(shares.tools);
    shown.split_off(left_out)
}

/// The tools zone of a phone's drawer: the zone's own tools and every tool the bar has no slot for, so that each can be reached.
fn drawer_tools(tools: &[SidebarQuickAction], shares: BarSplit) -> Vec<(usize, &SidebarQuickAction)> {
    let in_bar: Vec<usize> = bar_tools(tools, shares).into_iter().map(|(index, _)| index).collect();
    tools.iter().enumerate().filter(|(index, tool)| tool.place.in_zone() || !in_bar.contains(index)).collect()
}

/// `root` (a closed sidebar) that opens on a swipe inward, by a finger or by a drag of the mouse. The strip follows a press on itself, the
/// phone's bar a press near the window's edge as well. Without an app to tell there is nothing to follow.
fn with_swipe(ctx: &Ctx, root: Dom) -> Dom {
    if ctx.on_event.is_none() {
        return root;
    }
    let swipe = RefAny::new(SwipeRef {
        on_event: ctx.on_event.clone(),
        edge: ctx.edge,
        anchor: None,
        fired: false,
    });
    // the press must land on the sidebar (or at the edge); the moves and the end are followed wherever the pointer goes
    let mut list = alloc::vec![
        callback(EventFilter::Hover(HoverEventFilter::MouseDown), swipe.clone(), on_swipe_press),
        callback(EventFilter::Hover(HoverEventFilter::TouchStart), swipe.clone(), on_swipe_press),
        callback(EventFilter::Window(WindowEventFilter::MouseMove), swipe.clone(), on_swipe_mouse_move),
        callback(EventFilter::Window(WindowEventFilter::TouchMove), swipe.clone(), on_swipe_touch_move),
        callback(EventFilter::Window(WindowEventFilter::MouseUp), swipe.clone(), on_swipe_end),
        callback(EventFilter::Window(WindowEventFilter::TouchEnd), swipe.clone(), on_swipe_end),
        callback(EventFilter::Window(WindowEventFilter::TouchCancel), swipe.clone(), on_swipe_end),
    ];
    if ctx.closed.is_bar() {
        list.push(callback(EventFilter::Window(WindowEventFilter::MouseDown), swipe.clone(), on_edge_press));
        list.push(callback(EventFilter::Window(WindowEventFilter::TouchStart), swipe, on_edge_press));
    }
    on_all(root, list)
}

// ---- the bar of a phone ----

/// The style of a slot of the bar: an equal share of its width and a finger's height, the icon over the word (beside it in the low bar).
fn slot_css(ctx: &Ctx, lit: bool) -> String {
    let (direction, gap, pad) = match ctx.closed {
        ClosedSidebar::LowBar => ("row", 8, "0px 8px"),
        ClosedSidebar::Bar | ClosedSidebar::Strip => ("column", 2, "2px"),
    };
    format!(
        "display: flex; flex-direction: {direction}; align-items: center; justify-content: center; gap: {gap}px; \
         box-sizing: border-box; flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-width: {BAR_SLOT_MIN}px; \
         max-width: {BAR_SLOT_MAX}px; min-height: {}px; padding: {pad}; position: relative; overflow: hidden; \
         border-radius: 6px; cursor: pointer; color: {}; font-weight: {}; ",
        // the bar's hairline is the first of its px
        ctx.closed.bar_height() - 1.0,
        if lit { ctx.look.active } else { ctx.look.quiet },
        if lit { 600 } else { 400 }
    )
}

/// The states of a slot of the bar.
fn slot_states(ctx: &Ctx, css: &mut String) {
    let _ = write!(
        css,
        ":hover {{ color: {a}; }} :active {{ color: {a}; opacity: 0.6; }} \
         :focus-visible {{ color: {a}; box-shadow: inset 0px 0px 0px 2px #4a8be8; }}",
        a = ctx.look.active
    );
}

/// What stands in a slot of the bar: the icon and its word, which is cut where the slot ends.
fn slot_face(ctx: &Ctx, glyph: Dom, word: AzString) -> Vec<Dom> {
    let fits = match ctx.closed {
        ClosedSidebar::LowBar => "min-width: 0px;",
        ClosedSidebar::Bar | ClosedSidebar::Strip => "width: 100%; text-align: center;",
    };
    let word = styled(
        widget_p_with_text(word),
        &format!(
            "{fits} margin: 0px; font-size: {BAR_WORD_PX}px; line-height: 1.2; overflow: hidden; white-space: nowrap; \
             text-overflow: ellipsis; color: inherit;"
        ),
    )
    .with_ids_and_classes(classes(SIDEBAR_BAR_WORD_CLASS, &[]));
    alloc::vec![glyph, word]
}

/// A page of the app in the bar.
fn bar_page(ctx: &Ctx, row: &SidebarRow, index: usize) -> Dom {
    let mut css = slot_css(ctx, row.selected);
    slot_states(ctx, &mut css);
    let tint = row.tint.as_ref().map_or_default(|c| rgb_css(*c));
    let glyph = icon(row.icon.as_str(), BAR_ICON_PX, if tint.is_empty() { "inherit" } else { tint.as_str() });
    // a document's state is a small dot at the corner of its icon
    let glyph = if row.has_pie() {
        icon_with_dot(ctx, Some(glyph), BAR_ICON_PX + 2.0, row, None)
    } else {
        glyph
    };
    page_button(ctx, row, index, slot_face(ctx, glyph, row.label.clone()), &css)
}

/// A tool of the app in the bar, with its colour under the icon when it has one.
fn bar_tool(ctx: &Ctx, action: &SidebarQuickAction, index: usize) -> Dom {
    let mut css = slot_css(ctx, action.state == SidebarQuickState::On);
    if action.state == SidebarQuickState::Disabled {
        css.push_str("opacity: 0.4; cursor: default; ");
    } else {
        slot_states(ctx, &mut css);
    }
    let mut parts: Vec<Dom> = alloc::vec![icon(action.icon.as_str(), BAR_ICON_PX, "inherit")];
    if let Some(c) = action.swatch.as_ref() {
        parts.push(styled(
            Dom::create_div(),
            &format!(
                "position: absolute; left: 2px; right: 2px; bottom: -1px; height: 3px; border-radius: 1px; background: {};",
                rgb_css(*c)
            ),
        ));
    }
    let glyph = styled(Dom::create_div().with_children(DomVec::from_vec(parts)), "position: relative; flex-shrink: 0;");
    rail_tool(ctx, action, index, slot_face(ctx, glyph, action.label.clone()), &css)
}

/// The status of the sidebar that needs attention most, if one does.
fn status_to_notice(statuses: &[SidebarStatus]) -> Option<&SidebarStatus> {
    let of = |tone: PieTone| statuses.iter().find(|status| status.tone == tone);
    of(PieTone::Danger).or_else(|| of(PieTone::Warning))
}

/// The bar's first button: it opens the drawer, and carries a dot when a status in the drawer needs attention.
fn bar_menu(ctx: &Ctx, statuses: &[SidebarStatus]) -> Dom {
    let mut css = slot_css(ctx, false);
    slot_states(ctx, &mut css);
    let mut parts: Vec<Dom> = alloc::vec![icon("menu", BAR_ICON_PX, "inherit")];
    let notice = status_to_notice(statuses);
    if let Some(status) = notice {
        parts.push(
            styled(
                Dom::create_div(),
                &format!(
                    "position: absolute; right: -2px; top: -1px; width: 9px; height: 9px; border-radius: 5px; background: {};",
                    dot_ink(status.tone)
                ),
            )
            .with_ids_and_classes(classes(SIDEBAR_BAR_DOT_CLASS, &[])),
        );
    }
    let glyph = styled(Dom::create_div().with_children(DomVec::from_vec(parts)), "position: relative; flex-shrink: 0;");
    let word = AzString::tr("azul-sidebar-menu");
    let node = styled(Dom::create_div().with_children(DomVec::from_vec(slot_face(ctx, glyph, word.clone()))), &css)
        .with_ids_and_classes(classes(SIDEBAR_TOGGLE_CLASS, &[]))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: azul_css::OptionString::Some(word),
            description: notice.map(|status| AzString::from(status.spoken())).into(),
            states: AccessibilityStateVec::from_vec(alloc::vec![AccessibilityState::Collapsed]),
            ..Default::default()
        })
        .with_tab_index(TabIndex::Auto);
    let open = event(SidebarEventKind::StateChanged, SidebarState::Expanded);
    on(node, EventFilter::Hover(HoverEventFilter::Click), ctx.part(open), on_part_click)
}

/// The closed sidebar of a phone: a bar at the foot of the window, as wide as it is.
fn bar_dom(
    ctx: &Ctx,
    pages: Vec<Dom>,
    tools: Vec<(usize, &SidebarQuickAction)>,
    statuses: &[SidebarStatus],
    label: AzString,
) -> Dom {
    let mut slots: Vec<Dom> = alloc::vec![bar_menu(ctx, statuses)];
    slots.extend(pages);
    slots.extend(tools.into_iter().map(|(index, tool)| bar_tool(ctx, tool, index)));
    if ctx.edge == Edge::Right {
        // the drawer's button stands at the side the drawer comes from
        slots.rotate_left(1);
    }
    let css = format!(
        "display: flex; flex-direction: row; justify-content: center; align-items: stretch; flex-grow: 0; flex-shrink: 0; \
         width: 100%; box-sizing: border-box; padding: 0px 4px; overflow: hidden; position: relative; user-select: none; \
         border-top: 1px solid system:separator; {} {}",
        ctx.look.root,
        chrome_text_cap()
    );
    let bar = styled(Dom::create_nav().with_children(DomVec::from_vec(slots)), &css)
        .with_ids_and_classes(classes(
            SIDEBAR_CLASS,
            &[(true, SIDEBAR_RAIL_CLASS), (true, SIDEBAR_BAR_CLASS), (ctx.phone, SIDEBAR_PHONE_CLASS)],
        ))
        .with_accessibility_info(AccessibilityInfo::named(label, AccessibilityRole::Pane));
    with_swipe(ctx, bar)
}

/// What the app handed in, held to the limits (with one diagnostic per kind).
fn limited(mut sections: Vec<SidebarSection>, mut statuses: Vec<SidebarStatus>) -> (Vec<SidebarSection>, Vec<SidebarStatus>) {
    let mut budget = MAX_ROWS;
    let mut dropped = 0usize;
    for section in &mut sections {
        let rows = section.rows.as_ref();
        if rows.len() > budget {
            dropped += rows.len() - budget;
            let kept: Vec<SidebarRow> = rows[..budget].to_vec();
            section.rows = SidebarRowVec::from_vec(kept);
            budget = 0;
        } else {
            budget -= rows.len();
        }
    }
    if dropped > 0 {
        azul_core::diagnostics::emit_once(0x51de_ba01, || {
            format!("Sidebar: {dropped} row(s) past the limit of {MAX_ROWS} were dropped")
        });
    }
    if statuses.len() > MAX_STATUSES {
        let extra = statuses.len() - MAX_STATUSES;
        statuses.truncate(MAX_STATUSES);
        azul_core::diagnostics::emit_once(0x51de_ba02, || {
            format!("Sidebar: {extra} status indicator(s) past the limit of {MAX_STATUSES} were dropped")
        });
    }
    (sections, statuses)
}

/// The sidebar's DOM.
#[allow(clippy::too_many_lines)] // one build: the handle, the rail, the expanded column
fn build(sb: Sidebar) -> Dom {
    let Sidebar {
        header,
        on_event,
        sections,
        statuses,
        quick_access,
        closed_groups,
        label,
        help,
        dom_id,
        user,
        theme,
        state,
        surface,
        section_layout,
        form,
        expanded_width,
        controls_left,
        controls_height: controls_h,
        frame_width,
        handle_in_cycle,
    } = sb;
    // the default name of the list (`Sidebar::create`: a const fn cannot declare a key) is the engine's word, in the window's language
    let label = if label.as_str() == DEFAULT_LABEL { AzString::tr("azul-sidebar-label") } else { label };
    let phone = form.is_phone();
    let look = surface.look();
    let mut col = column_width(state, form, expanded_width, controls_left);
    // a frame of a known width: the drawer's share is a width in px as well, so the column can
    // be tweened between its states
    if frame_width.is_finite() && frame_width > 0.0 && col.percent > 0.0 {
        col = SidebarColumnWidth {
            px: col.in_frame(frame_width),
            percent: 0.0,
            max_px: 0.0,
        };
    }
    let (sections, statuses) = limited(sections.into_library_owned_vec(), statuses.into_library_owned_vec());
    let tools = limited_tools(quick_access.into_library_owned_vec());

    // the keyboard stop: the selected row, else the first
    let mut flat: Vec<(usize, usize)> = Vec::new(); // (section, row) in the app's order
    for (si, section) in sections.iter().enumerate() {
        for ri in 0..section.rows.as_ref().len() {
            flat.push((si, ri));
        }
    }
    let selected = flat.iter().position(|&(si, ri)| sections[si].rows.as_ref()[ri].selected);
    let rail_rows: Vec<usize> = flat
        .iter()
        .enumerate()
        .filter(|(_, &(si, ri))| sections[si].rows.as_ref()[ri].is_rail_button())
        .map(|(i, _)| i)
        .collect();
    let stops = match state {
        SidebarState::Rail | SidebarState::Handle => {
            alloc::vec![selected.filter(|s| rail_rows.contains(s)).or_else(|| rail_rows.first().copied()).unwrap_or(0)]
        }
        SidebarState::Expanded => match section_layout {
            SidebarSectionLayout::List => alloc::vec![selected.unwrap_or(0)],
            SidebarSectionLayout::Stacked => stops_of_stack(&sections),
        },
    };
    let edge = sidebar_edge(BUILT_FOR);
    let closed = ClosedSidebar::of(form);
    let ctx = Ctx {
        edge,
        state,
        phone,
        touch: phone || TOUCH_PLATFORM,
        look,
        on_event,
        closed,
        stops,
    };
    // what a phone's bar has room for; the drawer shows the tools that are not in it
    let shares = bar_split(rail_rows.len(), rail_tools(&tools).len());

    // ---- a phone's closed sidebar: the bar at the foot, whatever the app calls the closed state ----
    if state != SidebarState::Expanded && closed.is_bar() {
        let open = selected.and_then(|at| rail_rows.iter().position(|row| *row == at));
        let pages: Vec<Dom> = bar_pages(rail_rows.len(), open, shares.pages)
            .into_iter()
            .filter_map(|at| {
                let index = *rail_rows.get(at)?;
                let &(si, ri) = flat.get(index)?;
                Some(bar_page(&ctx, &sections[si].rows.as_ref()[ri], index))
            })
            .collect();
        let bar = bar_dom(&ctx, pages, bar_tools(&tools, shares), &statuses, label);
        return with_dom_id(bar, &dom_id);
    }

    let state_class = match state {
        SidebarState::Expanded => SIDEBAR_EXPANDED_CLASS,
        SidebarState::Rail => SIDEBAR_RAIL_CLASS,
        SidebarState::Handle => SIDEBAR_HANDLE_CLASS,
    };
    // the rail's buttons reach over the main view beside it (the hit slop): it clips nothing and
    // lies above what follows it
    let overflow = if state == SidebarState::Rail {
        "overflow: visible; z-index: 6;"
    } else {
        "overflow: hidden;"
    };
    // the default width of an expanded desktop sidebar grows with the system's text size; a width the app chose (a user's drag) is in px
    let grows_with_text =
        state == SidebarState::Expanded && !phone && !(expanded_width.is_finite() && expanded_width > 0.0);
    let mut root_css = format!(
        "display: flex; flex-direction: column; flex-shrink: 0; flex-grow: 0; height: 100%; box-sizing: border-box; \
         {overflow} position: relative; font-size: {}px; user-select: none; \
         {}: 1px solid system:separator; {} {} {}",
        // the wireframe's 12.5 px row text at the phone's scale is 20
        if phone { 20.0 } else { 13.0 },
        edge.inner_border(),
        if grows_with_text { default_width_css(col) } else { width_css(col) },
        // the column slides between its states (a transition of the width: it needs a width in px
        // on both sides, see `frame_width`; where the engine does not tween, the width jumps)
        if col.percent > 0.0 { "" } else { "animation: width 200ms ease-out;" },
        look.root
    );
    match state {
        SidebarState::Rail => {
            // the rail is chrome: its glyphs and digits keep to its 18 px column whatever the text size is
            let _ = write!(root_css, " align-items: {}; {}", edge.align_start(), chrome_text_cap());
        }
        SidebarState::Handle => root_css.push_str(" align-items: center;"),
        SidebarState::Expanded => {}
    }
    let root_classes = classes(
        SIDEBAR_CLASS,
        &[(true, state_class), (phone, SIDEBAR_PHONE_CLASS)],
    );
    let landmark = AccessibilityInfo::named(label.clone(), AccessibilityRole::Pane);

    // ---- the 16 px handle ----
    if state == SidebarState::Handle {
        let grab = styled(
            Dom::create_div(),
            &format!("width: 4px; height: 44px; border-radius: 3px; background: {}; opacity: 0.5;", look.ink),
        )
        .with_ids_and_classes(classes(SIDEBAR_GRAB_CLASS, &[]));
        let handle = styled(
            Dom::create_div().with_child(grab),
            "display: flex; align-items: center; justify-content: center; flex-grow: 1; width: 100%; cursor: pointer;",
        )
        .with_accessibility_info(AccessibilityInfo::named(AzString::tr("azul-sidebar-show"), AccessibilityRole::PushButton))
        .with_tab_index(TabIndex::Auto);
        let next = state.from_handle();
        let handle = on(
            handle,
            EventFilter::Hover(HoverEventFilter::Click),
            ctx.part(event(SidebarEventKind::StateChanged, next)),
            on_part_click,
        );
        let mut root = with_dom_id(
            styled(Dom::create_nav().with_child(handle), &root_css)
                .with_ids_and_classes(root_classes)
                .with_accessibility_info(landmark),
            &dom_id,
        );
        // a handle has no band for the controls: they sit over its top where the app leaves room
        let _ = controls_h;
        root.root.set_tab_index(TabIndex::NoKeyboardFocus);
        return root;
    }

    let expanded = state == SidebarState::Expanded;
    let mut kids: Vec<Dom> = Vec::new();

    // ---- the band the OS's window controls sit in (a phone has none) ----
    let band = if phone { 0.0 } else { controls_height(controls_left, controls_h) };
    if band > 0.0 {
        kids.push(
            styled(
                Dom::create_div(),
                &format!("flex-shrink: 0; width: 100%; height: {band}px; -azul-app-region: drag;"),
            )
            .with_ids_and_classes(classes(SIDEBAR_CONTROLS_CLASS, &[])),
        );
    }

    // ---- the rail: navigation at the top, quick access at the bottom, then the foot ----
    if !expanded {
        // every group is as wide as the face and its slop, so that the slop is inside the group's
        // own clip; the rail itself clips nothing
        let group_w = ctx.rail_w() + RAIL_SLOP;
        let mut nav: Vec<Dom> = Vec::new();
        let mut index = 0usize;
        for section in &sections {
            let mut buttons: Vec<Dom> = Vec::new();
            for row in section.rows.as_ref() {
                if row.is_rail_button() {
                    buttons.push(rail_button(&ctx, row, index));
                }
                index += 1;
            }
            if buttons.is_empty() {
                continue;
            }
            nav.extend(buttons);
        }
        // in a window too short for the rail the tools strip below it gives way first (its `flex-shrink`), so the
        // navigation keeps two buttons whole, or as many as it has; then it scrolls, and the foot stays in the window
        let kept_h = match nav.len() {
            0 => 0.0,
            1 => ctx.slot_h(),
            _ => 2.0 * ctx.slot_h(),
        };
        kids.push(
            styled(
                Dom::create_div().with_children(DomVec::from_vec(nav)),
                &format!(
                    "display: flex; flex-direction: column; align-items: {}; flex-shrink: 1; min-height: {}px; \
                     width: {group_w}px; overflow-y: auto; overflow-x: hidden; scrollbar-width: none; padding: 4px 0px;",
                    edge.align_start(),
                    kept_h
                ),
            )
            .with_ids_and_classes(classes(SIDEBAR_LIST_CLASS, &[]))
            .with_accessibility_info(AccessibilityInfo::named(label, AccessibilityRole::Outline)),
        );
        let quick = rail_tools(&tools);
        if !quick.is_empty() {
            let buttons: Vec<Dom> = quick.iter().map(|&(i, a)| quick_button(&ctx, a, i)).collect();
            kids.push(
                styled(
                    Dom::create_div().with_children(DomVec::from_vec(buttons)),
                    // the strip gives way before the foot does: in a window too short for it, it scrolls inside
                    // itself and the toggle stays in the window
                    &format!(
                        "display: flex; flex-direction: column; align-items: {}; flex-shrink: 100000; min-height: 0px; \
                         width: {group_w}px; overflow-y: auto; overflow-x: hidden; scrollbar-width: none;",
                        edge.align_start()
                    ),
                )
                .with_ids_and_classes(classes(SIDEBAR_QUICK_CLASS, &[])),
            );
        }
        let mut foot: Vec<Dom> = Vec::new();
        if !help.as_str().is_empty() {
            foot.push(rail_foot_button(
                &ctx,
                "help",
                help,
                SIDEBAR_HELP_CLASS,
                event(SidebarEventKind::HelpClicked, state),
            ));
        }
        // The account button opens the sidebar, where the user area has its label and its buttons.
        if !user.is_empty() {
            foot.push(rail_foot_button(
                &ctx,
                user.icon_name(),
                user_name(&user),
                SIDEBAR_USER_CLASS,
                event(SidebarEventKind::StateChanged, SidebarState::Expanded),
            ));
        }
        for status in &statuses {
            foot.push(status_dom(&ctx, status, false, theme));
        }
        foot.push(rail_foot_button(
            &ctx,
            "chevron_right",
            AzString::tr("azul-sidebar-expand"),
            SIDEBAR_TOGGLE_CLASS,
            event(SidebarEventKind::StateChanged, state.toggled(handle_in_cycle)),
        ));
        kids.push(
            styled(
                Dom::create_div().with_children(DomVec::from_vec(foot)),
                &format!(
                    "display: flex; flex-direction: column; align-items: {}; flex-shrink: 0; margin-top: 8px; \
                     width: {group_w}px; padding: 0px 0px 6px 0px;",
                    edge.align_start()
                ),
            )
            .with_ids_and_classes(classes(SIDEBAR_FOOT_CLASS, &[])),
        );
        // the free height of the window is under the expand button, not over it
        kids.push(styled(Dom::create_div(), "flex-grow: 1; flex-shrink: 1; min-height: 0px;"));
        let root = with_dom_id(
            styled(Dom::create_nav().with_children(DomVec::from_vec(kids)), &root_css)
                .with_ids_and_classes(root_classes)
                .with_accessibility_info(landmark),
            &dom_id,
        );
        return with_swipe(&ctx, root);
    }

    // ---- the expanded sidebar ----
    if let Some(h) = header.into_option() {
        kids.push(h);
    }
    kids.push(match section_layout {
        SidebarSectionLayout::List => list_dom(&ctx, &sections, label),
        SidebarSectionLayout::Stacked => stack_dom(&ctx, &sections, label),
    });

    // ---- the tools zone: the bottom-aligned half, the app's buttons in groups ----
    let zone = if closed.is_bar() { drawer_tools(&tools, shares) } else { zone_tools(&tools) };
    if !zone.is_empty() {
        kids.push(rule("width: calc(100% - 20px);"));
        kids.push(tools_zone(&ctx, &zone, closed_groups));
    }

    // ---- the foot: help, the user area, the status indicators, the toggle ----
    let mut foot: Vec<Dom> = Vec::new();
    if !help.as_str().is_empty() {
        foot.push(foot_row(
            &ctx,
            "help",
            help,
            SIDEBAR_HELP_CLASS,
            event(SidebarEventKind::HelpClicked, state),
        ));
    }
    if !user.is_empty() {
        foot.push(user_row(&ctx, &user));
    }
    for status in &statuses {
        foot.push(status_dom(&ctx, status, true, theme));
    }
    foot.push(foot_row(
        &ctx,
        "chevron_left",
        AzString::tr("azul-sidebar-collapse"),
        SIDEBAR_TOGGLE_CLASS,
        event(SidebarEventKind::StateChanged, state.toggled(handle_in_cycle)),
    ));
    kids.push(rule("width: calc(100% - 20px);"));
    kids.push(
        styled(
            Dom::create_div().with_children(DomVec::from_vec(foot)),
            "display: flex; flex-direction: column; flex-shrink: 0; width: 100%; padding: 0px 0px 8px 0px;",
        )
        .with_ids_and_classes(classes(SIDEBAR_FOOT_CLASS, &[])),
    );

    with_dom_id(
        styled(Dom::create_nav().with_children(DomVec::from_vec(kids)), &root_css)
            .with_ids_and_classes(root_classes)
            .with_accessibility_info(landmark),
        &dom_id,
    )
}

/// `dom` with the DOM id the app asked for (none: as it is).
fn with_dom_id(dom: Dom, dom_id: &AzString) -> Dom {
    if dom_id.as_str().is_empty() {
        dom
    } else {
        dom.with_id(dom_id.clone())
    }
}

#[cfg(test)]
#[path = "sidebar_test.rs"]
mod sidebar_test;

#[cfg(test)]
#[path = "sidebar_row_extras_test.rs"]
mod sidebar_row_extras_test;

#[cfg(test)]
#[path = "sidebar_handlers_test.rs"]
mod sidebar_handlers_test;

#[cfg(test)]
#[path = "sidebar_user_test.rs"]
mod sidebar_user_test;

#[cfg(test)]
#[path = "sidebar_stack_test.rs"]
mod sidebar_stack_test;
