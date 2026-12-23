//! Tile widget - one item of a file manager's tile view: an icon beside a
//! column of the title, an optional CAPACITY BAR and a detail line. Windows
//! Explorer's "Computer" view is a grid of these: a drive icon, "Local Disk
//! (C:)", a blue bar that turns red when the disk is nearly full, and
//! "324 GB free of 456 GB".
//!
//! The bar is the [`ProgressBar`] widget (the tile picks its fill from the
//! theme: the capacity blue, or the alarm red past [`TileCapacity::is_nearly_full`]),
//! the text is [`TileCapacity::label`]. A tile without a capacity shows its
//! [`Tile::detail`] instead ("S3 bucket", "Folder"), a line under the title for
//! each of its lines. A line too long for the tile ends in an ellipsis.
//!
//! A tile is a keyboard stop and a list item for assistive technology; it
//! reports a click and a double-click (open) to the app, which owns the
//! selection ([`Tile::is_selected`]) and rebuilds.
//!
//! Key types: [`Tile`], [`TileCapacity`], [`TileOnClick`].

use alloc::vec::Vec;

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{
        Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec,
        TabIndex,
    },
    refany::RefAny,
};
use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    impl_option,
    props::{
        basic::{length::FloatValue, pixel::PixelValue},
        layout::{
            LayoutAlignItems, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutMinWidth, LayoutOverflow, StyleTextOverflow,
        },
        property::{CssProperty, StyleTextOverflowValue, StyleWhiteSpaceValue},
        style::{StyleBackgroundContentVec, StyleCursor, StyleUserSelect, StyleWhiteSpace},
    },
    AzString,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    file::DiskSpace,
    widgets::progressbar::ProgressBar,
};

static TILE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str("__azul-native-tile"))];
static TILE_ICON_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-tile-icon"))];
static TILE_COLUMN_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-tile-column"))];
static TILE_TITLE_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-tile-title"))];
static TILE_BAR_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str("__azul-native-tile-bar"))];
static TILE_DETAIL_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-tile-detail"))];

/// Callback invoked when a tile is clicked (a selection) or double-clicked
/// (an open).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type TileOnClickCallbackType = extern "C" fn(RefAny, CallbackInfo) -> Update;
impl_widget_callback!(
    TileOnClick,
    OptionTileOnClick,
    TileOnClickCallback,
    TileOnClickCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        TileOnClickCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: TILE_ON_CLICK_INVOKER,
    invoker_ty:     AzTileOnClickCallbackInvoker,
    thunk_fn:       az_tile_on_click_callback_thunk,
    setter_fn:      AzApp_setTileOnClickCallbackInvoker,
    from_handle_fn: AzTileOnClickCallback_createFromHostHandle,
    from_handle_byref_fn: AzTileOnClickCallback_createFromHostHandleByref,
}

/// How full a volume is: what the capacity bar and its "x free of y" text
/// show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct TileCapacity {
    /// The volume's size, in bytes.
    pub total: u64,
    /// The bytes still free.
    pub free: u64,
}

impl_option!(
    TileCapacity,
    OptionTileCapacity,
    [Debug, Copy, Clone, PartialEq, Eq]
);

impl TileCapacity {
    /// A capacity from the volume's size and its free bytes.
    ///
    /// # Arguments
    ///
    /// * `total` - Total value as `u64` (for example `0` or `1`).
    /// * `free` - Free value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `TileCapacity` instance ready for configuration or use.
    #[must_use]
    pub const fn create(total: u64, free: u64) -> Self {
        Self { total, free }
    }

    /// The bytes in use.
    #[must_use]
    pub const fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// The bar's fill: the used share of the volume, 0 to 100.
    #[must_use]
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn used_percent(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        ((self.used() as f64 / self.total as f64) * 100.0).clamp(0.0, 100.0) as f32
    }

    /// Whether less than a tenth of the volume is free - when Explorer
    /// paints the bar red.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn is_nearly_full(&self) -> bool {
        self.total > 0 && (self.free as f64) < (self.total as f64) * 0.1
    }

    /// Returns a formatted capacity label in English (for example `"324 GB free of 456 GB"`); the tile says it in the window's
    /// language.
    #[must_use]
    pub fn label(&self) -> AzString {
        AzString::from(crate::engine_words::in_english(&crate::engine_words::say(&self.words())))
    }

    /// [`Self::label`] as a part of a composed text (`crate::engine_words::say`).
    fn words(&self) -> String {
        use crate::engine_words::{word_with, WordArg};
        word_with(
            "azul-disk-free",
            &[
                ("free", WordArg::Text(DiskSpace::format_bytes(self.free).as_str())),
                ("total", WordArg::Text(DiskSpace::format_bytes(self.total).as_str())),
            ],
        )
    }
}

/// One tile of a tile view: an icon, a title, a capacity bar or a detail
/// line, a click and a double-click.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct Tile {
    /// The icon beside the column (a `Dom::create_icon` name: "storage",
    /// "folder", "cloud"), or empty for an empty slot of the same width.
    pub icon: AzString,
    /// The first line: the drive's or file's name.
    pub title: AzString,
    /// The lines under the title when the tile has no capacity ("S3 bucket");
    /// a line break starts another line ("Code from your banking app\nvia Stripe").
    pub detail: AzString,
    /// The capacity bar and its "x free of y" text; `None` shows `detail`.
    pub capacity: OptionTileCapacity,
    /// Fires on a click: the app selects the tile and rebuilds.
    pub on_click: OptionTileOnClick,
    /// Fires on a double-click: the app opens what the tile stands for.
    pub on_double_click: OptionTileOnClick,
    /// Widget theme pinned via `with_theme`, or `None` to follow the app theme.
    pub theme: crate::widgets::themes::OptionUiTheme,
    /// Drawn as the selected item, and announced as such.
    pub is_selected: bool,
}

/// What a theme decides about a tile: the SKIN of each part, laid over the
/// part's base (the tile's structure, the same in every theme: `TILE_*_BASE`)
/// by [`build`]; built by `themes::flat::tile_look` and
/// `themes::flora::tile_look`.
pub(crate) struct TileLook {
    /// The tile's box at rest, its hover and focus states included.
    pub tile: Vec<CssPropertyWithConditions>,
    /// Added to the box when the tile is selected.
    pub tile_selected: Vec<CssPropertyWithConditions>,
    /// The icon (or the empty slot in its place).
    pub icon: Vec<CssPropertyWithConditions>,
    /// The title line.
    pub title: Vec<CssPropertyWithConditions>,
    /// The detail / capacity line.
    pub detail: Vec<CssPropertyWithConditions>,
    /// The box around the capacity bar.
    pub bar: Vec<CssPropertyWithConditions>,
    /// The bar's height, in px.
    pub bar_height: isize,
    /// The bar's track.
    pub bar_track: StyleBackgroundContentVec,
    /// The bar's fill.
    pub bar_fill: StyleBackgroundContentVec,
    /// The bar's fill when the volume is nearly full.
    pub bar_fill_alarm: StyleBackgroundContentVec,
    /// The theme's marker class on the tile, if it has one.
    pub marker: Option<&'static str>,
}

// ---- the base: a tile's structure, in every theme ----

/// The tile: a row of the icon and the column, a click target whose text a
/// drag never selects.
pub(crate) static TILE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The icon keeps its size beside the column.
pub(crate) static TILE_ICON_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// The column takes the rest of the tile and may shrink below its text.
pub(crate) static TILE_COLUMN_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
];

/// A text line of the column: one line, cut at the column's edge where it ends
/// in an ellipsis, never through a letter.
pub(crate) static TILE_LINE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
        StyleWhiteSpace::Nowrap,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::TextOverflow(StyleTextOverflowValue::Exact(
        StyleTextOverflow::Ellipsis,
    ))),
];

/// The bar's box: a block across the column.
pub(crate) static TILE_BAR_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
];

impl Tile {
    /// A tile with `title`, no icon, no detail, no capacity.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Tile` instance ready for configuration or use.
    #[must_use]
    pub fn create(title: AzString) -> Self {
        Self {
            icon: AzString::from_const_str(""),
            title,
            detail: AzString::from_const_str(""),
            capacity: OptionTileCapacity::None,
            on_click: None.into(),
            on_double_click: None.into(),
            theme: crate::widgets::themes::OptionUiTheme::None,
            is_selected: false,
        }
    }

    /// The icon beside the column (a `Dom::create_icon` name).
    pub fn set_icon(&mut self, icon: AzString) {
        self.icon = icon;
    }

    /// Builder method for `set_icon`.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.set_icon(icon);
        self
    }

    /// The line under the title when the tile has no capacity.
    pub fn set_detail(&mut self, detail: AzString) {
        self.detail = detail;
    }

    /// Builder method for `set_detail`.
    #[must_use]
    pub fn with_detail(mut self, detail: AzString) -> Self {
        self.set_detail(detail);
        self
    }

    /// The capacity bar and its text.
    pub const fn set_capacity(&mut self, capacity: TileCapacity) {
        self.capacity = OptionTileCapacity::Some(capacity);
    }

    /// Builder method for `set_capacity`.
    #[must_use]
    pub const fn with_capacity(mut self, capacity: TileCapacity) -> Self {
        self.set_capacity(capacity);
        self
    }

    /// Draw and announce the tile as selected.
    pub const fn set_selected(&mut self, selected: bool) {
        self.is_selected = selected;
    }

    /// Builder method for `set_selected`.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.set_selected(selected);
        self
    }

    /// Pin the widget theme; unset, the tile follows the app theme.
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// The click: the app selects the tile.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TileOnClickCallback` invoked by `Tile::set_on_click` (`TileOnClickCallback` callback wrapper).
    pub fn set_on_click<C: Into<TileOnClickCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_click = Some(TileOnClick {
            callback: callback.into(),
            refany: data,
        })
        .into();
    }

    /// Builder method for `set_on_click`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TileOnClickCallback` invoked by `Tile::with_on_click` (`TileOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Tile` with `on click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_click<C: Into<TileOnClickCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_click(data, callback);
        self
    }

    /// The double-click: the app opens the tile.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TileOnClickCallback` invoked by `Tile::set_on_double_click` (`TileOnClickCallback` callback wrapper).
    pub fn set_on_double_click<C: Into<TileOnClickCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.on_double_click = Some(TileOnClick {
            callback: callback.into(),
            refany: data,
        })
        .into();
    }

    /// Builder method for `set_on_double_click`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TileOnClickCallback` invoked by `Tile::with_on_double_click` (`TileOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Tile` with `on double click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_double_click<C: Into<TileOnClickCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_double_click(data, callback);
        self
    }

    /// Replaces `self` with an empty tile and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(AzString::from_const_str(""));
        core::mem::swap(&mut s, self);
        s
    }

    /// The tile's DOM. The look comes from the theme module
    /// (`themes::flat::tile` / `themes::flora::tile`); `None` carries both
    /// looks, each in its `@theme(<name>)` block, and the app theme picks.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Tile::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        use crate::widgets::themes::UiTheme;
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flora) => crate::widgets::themes::flora::tile(self),
            Some(UiTheme::Flat) => crate::widgets::themes::flat::tile(self),
            // No theme: follow the app theme - both looks in one DOM, each
            // inside its `@theme(<name>)` block, and the app theme picks.
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::tile,
                crate::widgets::themes::flora::tile,
            ),
        })
    }
}

impl Default for Tile {
    fn default() -> Self {
        Self::create(AzString::from_const_str(""))
    }
}

impl From<Tile> for Dom {
    fn from(t: Tile) -> Self {
        t.dom()
    }
}

/// A click hook as the engine wires it on the tile's root.
fn hook(event: EventFilter, on: OptionTileOnClick) -> Option<CoreCallbackData> {
    on.into_option().map(|TileOnClick { refany, callback }| {
        CoreCallbackData::create(
            event,
            refany,
            CoreCallback {
                cb: callback.cb as *const () as usize,
                ctx: callback.ctx,
            },
        )
    })
}

/// The tile's DOM in `look`: root [icon, column [title, (bar, capacity text)
/// | detail]]. Every part is its base (the structure), then the look's skin.
pub(crate) fn build(tile: Tile, look: &TileLook) -> Dom {
    let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
        CssPropertyWithConditionsVec::from_vec(crate::widgets::themes::decl::on_base(base, skin))
    };
    let Tile {
        icon,
        title,
        detail,
        capacity,
        on_click,
        on_double_click,
        theme,
        is_selected,
    } = tile;

    // The icon, or an empty slot of the icon's size so the columns line up.
    let icon_node = if icon.as_str().is_empty() {
        Dom::create_div()
    } else {
        Dom::create_icon(icon)
    }
    .with_ids_and_classes(IdOrClassVec::from_const_slice(TILE_ICON_CLASS))
    .with_css_props(part(TILE_ICON_BASE, &look.icon));

    let line = |text: AzString, class: &'static [IdOrClass], skin: &[CssPropertyWithConditions]| {
        crate::widgets::widget_p_with_text(text)
            .with_ids_and_classes(IdOrClassVec::from_const_slice(class))
            .with_css_props(part(TILE_LINE_BASE, skin))
    };

    let mut column = Vec::with_capacity(3);
    column.push(line(title.clone(), TILE_TITLE_CLASS, &look.title));
    match capacity.into_option() {
        Some(capacity) => {
            let fill = if capacity.is_nearly_full() {
                look.bar_fill_alarm.clone()
            } else {
                look.bar_fill.clone()
            };
            let mut bar = ProgressBar::create(capacity.used_percent())
                .with_height(PixelValue::const_px(look.bar_height))
                .with_bar_background(fill)
                .with_container_background(look.bar_track.clone())
                .with_accessibility_name(crate::engine_words::say(&alloc::format!(
                    "{}: {}",
                    crate::engine_words::verbatim(title.as_str()),
                    capacity.words()
                )));
            if let Some(theme) = theme.into_option() {
                bar = bar.with_theme(theme);
            }
            column.push(
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(TILE_BAR_CLASS))
                    .with_css_props(part(TILE_BAR_BASE, &look.bar))
                    .with_child(bar.dom()),
            );
            column.push(line(crate::engine_words::say(&capacity.words()), TILE_DETAIL_CLASS, &look.detail));
        }
        None => {
            for text in detail.as_str().split('\n').filter(|t| !t.is_empty()) {
                column.push(line(AzString::from(text), TILE_DETAIL_CLASS, &look.detail));
            }
        }
    }

    let column = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(TILE_COLUMN_CLASS))
        .with_css_props(part(TILE_COLUMN_BASE, &[]))
        .with_children(DomVec::from_vec(column));

    let mut skin = look.tile.clone();
    if is_selected {
        skin.extend(look.tile_selected.iter().cloned());
        skin.extend(crate::widgets::themes::decl::selected_mark());
    }
    let mut classes: Vec<IdOrClass> = TILE_CLASS.to_vec();
    if let Some(marker) = look.marker {
        classes.push(Class(AzString::from_const_str(marker)));
    }
    let callbacks: Vec<CoreCallbackData> = [
        hook(EventFilter::Hover(HoverEventFilter::Click), on_click),
        hook(
            EventFilter::Hover(HoverEventFilter::DoubleClick),
            on_double_click,
        ),
    ]
    .into_iter()
    .flatten()
    .collect();

    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(classes))
        .with_css_props(part(TILE_BASE, &skin))
        .with_tab_index(TabIndex::Auto)
        // An ITEM of the tile view, selected or not; its NAME is its title.
        .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
            role: azul_core::a11y::AccessibilityRole::ListItem,
            states: crate::widgets::roving::selection_states(is_selected),
            ..Default::default()
        })
        .with_callbacks(callbacks.into())
        .with_children(DomVec::from_vec(alloc::vec![icon_node, column]))
}

#[cfg(test)]
mod tile_tests {
    use std::sync::{Arc, Mutex};

    use azul_core::dom::NodeType;

    use super::*;
    use crate::widgets::themes::{theme_blocks::checks, UiTheme};

    const GB: u64 = 1024 * 1024 * 1024;

    fn has_class(node: &Dom, name: &str) -> bool {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    /// The text of a `p > text` label.
    fn text_of(node: &Dom) -> Option<&str> {
        match node.children.as_ref() {
            [only] => match only.root.get_node_type() {
                NodeType::Text(s) => Some(s.as_ref().as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    fn home() -> Tile {
        Tile::create(AzString::from("Home"))
            .with_icon(AzString::from("home"))
            .with_capacity(TileCapacity::create(456 * GB, 324 * GB))
    }

    fn bucket() -> Tile {
        Tile::create(AzString::from("S3 Drive"))
            .with_icon(AzString::from("cloud"))
            .with_detail(AzString::from("S3 bucket"))
    }

    #[test]
    fn a_capacity_says_how_much_is_free_of_the_total_and_when_it_is_nearly_full() {
        let c = TileCapacity::create(456 * GB, 324 * GB);
        assert_eq!(c.label().as_str(), "324 GB free of 456 GB");
        assert_eq!(c.used(), 132 * GB);
        assert!((c.used_percent() - 28.947).abs() < 0.01, "{}", c.used_percent());
        assert!(!c.is_nearly_full());
        let full = TileCapacity::create(100, 5);
        assert!(full.is_nearly_full(), "5% free is nearly full");
        assert!((full.used_percent() - 95.0).abs() < 0.01);
        assert!(!TileCapacity::create(100, 10).is_nearly_full(), "a tenth free is not");
        assert!(!TileCapacity::create(0, 0).is_nearly_full(), "no volume, no alarm");
        assert_eq!(TileCapacity::create(0, 0).used_percent(), 0.0);
    }

    #[test]
    fn a_capacity_tile_is_an_icon_beside_a_title_a_bar_and_the_free_text() {
        for theme in checks::BOTH {
            let dom = home().with_theme(theme).dom();
            let parts = dom.children.as_ref();
            assert_eq!(parts.len(), 2, "{}: icon, column", theme.name());
            assert!(has_class(&parts[0], "__azul-native-tile-icon"), "{}", theme.name());
            assert!(
                matches!(parts[0].root.get_node_type(), NodeType::Icon(_)),
                "{}: the icon is an icon node",
                theme.name()
            );
            let column = parts[1].children.as_ref();
            assert_eq!(column.len(), 3, "{}: title, bar, text", theme.name());
            assert_eq!(text_of(&column[0]), Some("Home"));
            assert!(
                has_class(&column[1], "__azul-native-tile-bar"),
                "{}: the bar sits between the title and the text",
                theme.name()
            );
            assert!(
                column[1].children.as_ref()[0].root.is_virtual_view_node(),
                "{}: the bar is the progress bar widget",
                theme.name()
            );
            assert!(matches!(
            column[2].children.as_ref()[0].root.get_node_type(),
            NodeType::Text(s) if crate::engine_words::in_english(s.as_ref()) == "324 GB free of 456 GB"
        ));
        }
    }

    #[test]
    fn a_tile_without_a_capacity_shows_its_detail_and_no_bar() {
        let dom = bucket().with_theme(UiTheme::Flat).dom();
        let column = dom.children.as_ref()[1].children.as_ref();
        assert_eq!(column.len(), 2, "title, detail");
        assert_eq!(text_of(&column[0]), Some("S3 Drive"));
        assert_eq!(text_of(&column[1]), Some("S3 bucket"));
        let bare = Tile::create(AzString::from("Empty"))
            .with_theme(UiTheme::Flat)
            .dom();
        assert_eq!(bare.children.as_ref()[1].children.as_ref().len(), 1);
        assert!(
            matches!(bare.children.as_ref()[0].root.get_node_type(), NodeType::Div),
            "no icon: an empty slot keeps the column in place"
        );
    }

    #[test]
    fn a_detail_with_a_line_break_shows_each_line_under_the_title() {
        // A payment method's tile says where the payer finishes and who takes the payment, on
        // a line each; one line would not hold both in a tile two to a line.
        for theme in checks::BOTH {
            let dom = Tile::create(AzString::from("BLIK"))
                .with_icon(AzString::from("dialpad"))
                .with_detail(AzString::from("Code from your banking app\nvia Stripe"))
                .with_theme(theme)
                .dom();
            let column = dom.children.as_ref()[1].children.as_ref();
            let lines: Vec<Option<&str>> = column.iter().map(text_of).collect();
            assert_eq!(
                lines,
                vec![
                    Some("BLIK"),
                    Some("Code from your banking app"),
                    Some("via Stripe")
                ],
                "{}",
                theme.name()
            );
            assert!(
                column[1..]
                    .iter()
                    .all(|line| has_class(line, "__azul-native-tile-detail")),
                "{}: both are detail lines",
                theme.name()
            );
        }
    }

    #[test]
    fn a_line_longer_than_its_tile_ends_in_an_ellipsis_not_in_a_cut_letter() {
        // Explorer's tiles: a name or a detail too long for the tile is cut at a letter and
        // ends in "...", never cut through a letter at the tile's edge.
        let ellipsis = CssProperty::TextOverflow(StyleTextOverflow::Ellipsis.into());
        for theme in checks::BOTH {
            for tile in [home(), bucket()] {
                let dom = tile.with_theme(theme).dom();
                for line in dom.children.as_ref()[1].children.as_ref() {
                    if has_class(line, "__azul-native-tile-bar") {
                        continue;
                    }
                    assert!(
                        line.root
                            .style
                            .iter_inline_properties()
                            .any(|(p, _)| *p == ellipsis),
                        "{}: {:?} is clipped without an ellipsis",
                        theme.name(),
                        text_of(line)
                    );
                }
            }
        }
    }

    #[test]
    fn a_selected_tile_says_so_and_every_tile_is_a_keyboard_stop() {
        use azul_core::a11y::{AccessibilityRole, AccessibilityState};
        let plain = home().with_theme(UiTheme::Flat).dom();
        let picked = home().with_selected(true).with_theme(UiTheme::Flat).dom();
        for dom in [&plain, &picked] {
            assert!(dom.root.get_tab_index().is_some());
            assert_eq!(
                dom.root.get_accessibility_info().map(|i| i.role),
                Some(AccessibilityRole::ListItem)
            );
        }
        let states = |dom: &Dom| {
            dom.root
                .get_accessibility_info()
                .map(|i| i.states.as_ref().to_vec())
                .unwrap_or_default()
        };
        assert_eq!(states(&plain), vec![AccessibilityState::Unselected]);
        assert_eq!(states(&picked), vec![AccessibilityState::Selected]);
        assert_ne!(
            plain.root.get_style(),
            picked.root.get_style(),
            "the selected tile is painted differently"
        );
    }

    type Log = Arc<Mutex<Vec<&'static str>>>;

    extern "C" fn record_click(mut data: RefAny, _info: CallbackInfo) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push("click");
        }
        Update::DoNothing
    }

    extern "C" fn record_open(mut data: RefAny, _info: CallbackInfo) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push("open");
        }
        Update::RefreshDom
    }

    #[test]
    fn a_tile_carries_its_click_and_double_click_on_its_root() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = home()
            .with_on_click(RefAny::new(log.clone()), record_click as TileOnClickCallbackType)
            .with_on_double_click(RefAny::new(log.clone()), record_open as TileOnClickCallbackType)
            .with_theme(UiTheme::Flat)
            .dom();
        let events: Vec<EventFilter> = dom
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .map(|cb| cb.event)
            .collect();
        assert_eq!(
            events,
            vec![
                EventFilter::Hover(HoverEventFilter::Click),
                EventFilter::Hover(HoverEventFilter::DoubleClick),
            ]
        );
        let none = home().with_theme(UiTheme::Flat).dom();
        assert!(none.root.get_callbacks().as_ref().is_empty());
    }

    #[test]
    fn a_click_and_a_double_click_reach_the_apps_callbacks_and_their_answer_is_kept() {
        use azul_core::{
            dom::{DomId, DomNodeId, NodeId},
            styled_dom::{NodeHierarchyItemId, StyledDom},
        };

        use crate::widgets::roving::test_support as rv;

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(
            home()
                .with_on_click(RefAny::new(log.clone()), record_click as TileOnClickCallbackType)
                .with_on_double_click(RefAny::new(log.clone()), record_open as TileOnClickCallbackType)
                .with_theme(UiTheme::Flat)
                .dom(),
        );
        let root = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
        };
        let (update, _) = rv::fire(&styled, root, EventFilter::Hover(HoverEventFilter::DoubleClick))
            .expect("the tile hears a double click");
        assert_eq!(update, Update::RefreshDom, "the app's answer is the engine's");
        let (update, _) = rv::fire(&styled, root, EventFilter::Hover(HoverEventFilter::Click))
            .expect("the tile hears a click");
        assert_eq!(update, Update::DoNothing);
        assert_eq!(log.lock().expect("log").as_slice(), ["open", "click"]);
    }

    #[test]
    fn a_tile_without_a_theme_follows_the_app_theme() {
        checks::assert_follows_the_app_theme(
            "tile",
            || home().dom(),
            |t: UiTheme| home().with_theme(t).dom(),
        );
        checks::assert_follows_the_app_theme(
            "tile (detail)",
            || bucket().with_selected(true).dom(),
            |t: UiTheme| bucket().with_selected(true).with_theme(t).dom(),
        );
    }

    #[test]
    fn a_flora_tile_carries_the_flora_marker() {
        let dom = home().with_theme(UiTheme::Flora).dom();
        assert!(has_class(&dom, "__azul-theme-flora"));
        assert!(!has_class(&home().with_theme(UiTheme::Flat).dom(), "__azul-theme-flora"));
    }
}
