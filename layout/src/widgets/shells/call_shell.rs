//! S10 - Call / capture: Meet, the camera, the screen recorder's capture
//! (04-app-shells.md, S10).
//!
//! ```text
//! ┌ header (call clock, REC, signal) ───────────────────┬────────────────┐
//! │ ┌────────────┐ ┌────────────┐ ┌────────────┐        │ PARTICIPANTS   │
//! │ │ You        │ │ Anna       │ │ Bob        │  tiles │ 👤 Anna   🎤   │
//! │ └────────────┘ └────────────┘ └────────────┘        │ 👤 Bob    🔇   │
//! │ ┌───────────────────────────────────────────┐       ├────────────────┤
//! │ │ shared screen                             │       │ devices        │
//! │ └───────────────────────────────────────────┘       │ 🎤 ▾  📷 ▾     │
//! ├─────────────────────────────────────────────────────┴────────────────┤
//! │   [🎤 Mute] [📷 Stop video] [🖥 Share] [✋] [💬] [👥]      [ Leave ] │
//! └──────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! An [`OfficeShell`] whose main pane (`shell-tiles`) lays the tiles out
//! as a wrapping grid - one column for one tile, two for up to four, three
//! for up to nine, four beyond (`VideoTileGrid`'s gallery layout; the tile's
//! width is what the app sizes its stream by) - beside an `<aside>` column
//! of the side panel (participants or chat, `shell-side-panel`) over the
//! devices panel (`shell-devices`), with the CONTROLS bar as the footer
//! (`shell-controls`, a labelled group: the app's own buttons, each a tab stop).
//!
//! Key types: [`CallShell`].

use alloc::vec::Vec;

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    dom::{Dom, DomVec, OptionDom},
};
use azul_css::{
    dynamic_selector::CssPropertyWithConditions,
    props::{
        basic::pixel::PixelValue,
        layout::{
            LayoutAlignContent, LayoutBoxSizing, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutMinHeight, LayoutMinWidth, LayoutOverflow, LayoutWidth,
        },
        property::CssProperty,
        basic::length::FloatValue,
    },
    AzString,
};

use super::{
    id_and_class, look_for,
    office_shell::{self, OfficeShell, ShellPane, ShellPaneKind},
    part, ShellLook, CHROME_ROW_BASE, GROW_COLUMN_BASE, WRAP_ROW_BASE,
};
use crate::widgets::themes::{OptionUiTheme, UiTheme};

/// The tile grid pane's DOM id.
pub const TILES_ID: &str = "shell-tiles";
/// The side column's DOM id (the side panel over the devices).
pub const SIDE_PANEL_ID: &str = "shell-side-panel";
/// The devices panel's DOM id.
pub const DEVICES_ID: &str = "shell-devices";
/// The controls bar's DOM id.
pub const CONTROLS_ID: &str = "shell-controls";
/// The tile grid's class.
pub const GRID_CLASS: &str = "__azul-native-call-shell-grid";
/// One tile cell's class.
pub const TILE_CLASS: &str = "__azul-native-call-shell-tile";
/// The side column's class.
pub const SIDE_CLASS: &str = "__azul-native-call-shell-side";
/// The side panel host's class.
pub const PANEL_CLASS: &str = "__azul-native-call-shell-panel";
/// The devices panel host's class.
pub const DEVICES_CLASS: &str = "__azul-native-call-shell-devices";
/// The controls bar's class.
pub const CONTROLS_CLASS: &str = "__azul-native-call-shell-controls";
/// The speaker layout's column (the stage over the filmstrip).
pub const SPEAKER_CLASS: &str = "__azul-native-call-shell-speaker";
/// The stage's cell (a shared screen, the active speaker).
pub const STAGE_CLASS: &str = "__azul-native-call-shell-stage";
/// The filmstrip under the stage: a row of the other tiles.
pub const FILMSTRIP_CLASS: &str = "__azul-native-call-shell-filmstrip";
/// A filmstrip cell's width (16:9 tiles: 99 px tall), in logical pixels.
pub const FILMSTRIP_CELL_PX: isize = 176;

/// The number of columns the gallery lays `count` tiles out in.
#[must_use]
pub const fn gallery_columns(count: usize) -> usize {
    match count {
        0 | 1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        _ => 4,
    }
}

/// S10: a tile grid beside the side panel and the devices, the controls
/// bar as the footer.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct CallShell {
    /// Optional header DOM (such as call timer, recording indicator, and signal quality), or `None` when omitted.
    pub header: OptionDom,
    /// The tiles (the camera, the remote videos, a shared screen).
    pub tiles: DomVec,
    /// The side panel (participants, chat).
    pub side_panel: OptionDom,
    /// The devices panel under the side panel.
    pub devices: OptionDom,
    /// The controls bar.
    pub controls: Dom,
    /// Optional primary stage DOM (shared screen or active speaker); when `Some`, shows the stage above a participant filmstrip, and when `None`, renders participants as an even gallery.
    pub stage: OptionDom,
    /// The tiles' share of the width beside the side column (default 0.75).
    pub tiles_ratio: f32,
    /// Widget theme override (`with_theme`), or `None` to follow the application theme.
    pub theme: OptionUiTheme,
}

impl CallShell {
    /// A shell of the tiles and the controls bar.
    #[must_use]
    pub const fn create(tiles: DomVec, controls: Dom) -> Self {
        Self {
            header: OptionDom::None,
            tiles,
            side_panel: OptionDom::None,
            devices: OptionDom::None,
            controls,
            stage: OptionDom::None,
            tiles_ratio: 0.75,
            theme: OptionUiTheme::None,
        }
    }

    /// The stage: shown large over a filmstrip of the tiles.
    pub fn set_stage(&mut self, stage: Dom) {
        self.stage = OptionDom::Some(stage);
    }

    /// Builder method for `set_stage`.
    #[must_use]
    pub fn with_stage(mut self, stage: Dom) -> Self {
        self.set_stage(stage);
        self
    }

    /// The header.
    pub fn set_header(&mut self, header: Dom) {
        self.header = OptionDom::Some(header);
    }

    /// Builder method for `set_header`.
    #[must_use]
    pub fn with_header(mut self, header: Dom) -> Self {
        self.set_header(header);
        self
    }

    /// Appends a tile.
    pub fn add_tile(&mut self, tile: Dom) {
        let mut v = self.tiles.clone().into_library_owned_vec();
        v.push(tile);
        self.tiles = DomVec::from_vec(v);
    }

    /// Builder method for `add_tile`.
    #[must_use]
    pub fn with_tile(mut self, tile: Dom) -> Self {
        self.add_tile(tile);
        self
    }

    /// The side panel.
    pub fn set_side_panel(&mut self, side_panel: Dom) {
        self.side_panel = OptionDom::Some(side_panel);
    }

    /// Builder method for `set_side_panel`.
    #[must_use]
    pub fn with_side_panel(mut self, side_panel: Dom) -> Self {
        self.set_side_panel(side_panel);
        self
    }

    /// The devices panel.
    pub fn set_devices(&mut self, devices: Dom) {
        self.devices = OptionDom::Some(devices);
    }

    /// Builder method for `set_devices`.
    #[must_use]
    pub fn with_devices(mut self, devices: Dom) -> Self {
        self.set_devices(devices);
        self
    }

    /// The tiles' share of the width beside the side column.
    pub const fn set_tiles_ratio(&mut self, ratio: f32) {
        self.tiles_ratio = ratio;
    }

    /// Builder method for `set_tiles_ratio`.
    #[must_use]
    pub const fn with_tiles_ratio(mut self, ratio: f32) -> Self {
        self.set_tiles_ratio(ratio);
        self
    }

    /// Pin the widget theme; unset, the shell follows the app theme.
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces `self` with an empty shell and returns the original.
    #[must_use]
    pub const fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(DomVec::from_const_slice(&[]), Dom::create_div());
        core::mem::swap(&mut s, self);
        s
    }

    /// The `OfficeShell` this shell is, its own parts (the tiles, the
    /// controls row, the devices) built in the shell's theme. The chrome
    /// the presets share (the F6 / splitter hooks) is set on it.
    #[must_use]
    pub fn office_shell(self) -> OfficeShell {
        let look = look_for(self.theme);
        office_shell_in(self, &look)
    }

    /// The shell's DOM.
    #[must_use]
    pub fn dom(self) -> Dom {
        let look = look_for(self.theme);
        office_shell::build(office_shell_in(self, &look), &look)
    }
}

impl From<CallShell> for Dom {
    fn from(s: CallShell) -> Self {
        s.dom()
    }
}

/// A tile cell: a column that keeps its share of the row's width and clips
/// its stream.
static CELL_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
];

/// The speaker layout: a column of the stage over the filmstrip.
static SPEAKER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
];

/// The stage's cell: takes the room the filmstrip leaves, clips its stream.
static STAGE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
];

/// The filmstrip: a row that keeps its height and scrolls sideways when the
/// tiles do not fit.
static FILMSTRIP_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
];

/// The tiles as an even gallery: `gallery_columns` columns, each cell its
/// share of the row.
fn gallery(tiles: Vec<Dom>, look: &ShellLook) -> Dom {
    let columns = gallery_columns(tiles.len());
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let share = (100.0 / columns as f32).floor() as isize;
    // A cell's share of the row includes its padding (border-box). With the default content-box a
    // cell of 50% and 4 px of padding is wider than half the row. Two of them do not fit one line,
    // and the gallery wraps to one column for two, three and four people.
    let cells: Vec<Dom> = tiles
        .into_iter()
        .map(|t| tile_cell(t, LayoutWidth::Px(PixelValue::const_percent(share)), true, look))
        .collect();
    // The rows keep their tile's height and the block sits in the middle. With the default
    // `align-content: stretch` every row takes an equal share of the grid's height. A 16:9 tile
    // then stands at the top of a tall empty cell, and the rows are far apart on a phone.
    let mut grid: Vec<CssPropertyWithConditions> = WRAP_ROW_BASE.to_vec();
    grid.push(CssPropertyWithConditions::simple(CssProperty::const_align_content(
        LayoutAlignContent::Center,
    )));
    Dom::create_div()
        .with_class(AzString::from_const_str(GRID_CLASS))
        .with_css_props(part(&grid, &look.tiles_grid))
        .with_children(DomVec::from_vec(cells))
}

/// The stage large, the tiles in a filmstrip of fixed-width cells under it
/// (none when there are no tiles).
fn speaker_layout(stage: Dom, tiles: Vec<Dom>, look: &ShellLook) -> Dom {
    let mut column = Dom::create_div()
        .with_class(AzString::from_const_str(SPEAKER_CLASS))
        .with_css_props(part(SPEAKER_BASE, &look.tiles_grid))
        .with_child(
            Dom::create_div()
                .with_class(AzString::from_const_str(STAGE_CLASS))
                .with_css_props(part(STAGE_BASE, &look.tile_cell))
                .with_child(stage),
        );
    if !tiles.is_empty() {
        let cells: Vec<Dom> = tiles
            .into_iter()
            .map(|t| tile_cell(t, LayoutWidth::Px(PixelValue::const_px(FILMSTRIP_CELL_PX)), false, look))
            .collect();
        column = column.with_child(
            Dom::create_div()
                .with_class(AzString::from_const_str(FILMSTRIP_CLASS))
                .with_css_props(part(FILMSTRIP_BASE, &[]))
                .with_children(DomVec::from_vec(cells)),
        );
    }
    column
}

/// One tile's cell, `width` wide. With `border_box` the width counts the cell's padding (a share of
/// the row). Without it the width is the tile's own (a filmstrip cell's 16:9 stream).
fn tile_cell(tile: Dom, width: LayoutWidth, border_box: bool, look: &ShellLook) -> Dom {
    let mut base: Vec<CssPropertyWithConditions> = CELL_BASE.to_vec();
    base.push(CssPropertyWithConditions::simple(CssProperty::const_width(width)));
    if border_box {
        base.push(CssPropertyWithConditions::simple(CssProperty::const_box_sizing(
            LayoutBoxSizing::BorderBox,
        )));
    }
    Dom::create_div()
        .with_class(AzString::from_const_str(TILE_CLASS))
        .with_css_props(part(&base, &look.tile_cell))
        .with_child(tile)
}

/// The [`OfficeShell`] this shell is, in `look`, built once.
/// The [`OfficeShell`] this shell is, in `look`.
fn office_shell_in(shell: CallShell, look: &ShellLook) -> OfficeShell {
    let CallShell {
        header,
        tiles,
        side_panel,
        devices,
        controls,
        stage,
        tiles_ratio,
        theme,
    } = shell;
    let tiles = tiles.into_library_owned_vec();
    let main = match stage.into_option() {
        Some(stage) => speaker_layout(stage, tiles, look),
        None => gallery(tiles, look),
    };

    let mut office = OfficeShell {
        title_row: header,
        status_bar: OptionDom::Some(
            Dom::create_div()
                .with_ids_and_classes(id_and_class(&AzString::from_const_str(CONTROLS_ID), CONTROLS_CLASS))
                .with_css_props(part(CHROME_ROW_BASE, &look.toolbar_row))
                // A labelled group, not a Toolbar. A toolbar is one tab stop, and the arrow keys move
                // between its items. A shell cannot give the app's own buttons that: each keeps its own
                // tab stop. Claiming the role made the a11y check of the Tab order fail for every call
                // ("a Toolbar with 6 Tab stops inside it").
                .with_accessibility_info(AccessibilityInfo::named(AzString::tr("azul-shell-call-controls"), AccessibilityRole::Grouping))
                .with_child(controls),
        ),
        theme,
        ..OfficeShell::create()
    }
    .with_pane(
        ShellPane::create(AzString::from_const_str(TILES_ID), main)
            .with_kind(ShellPaneKind::Main)
            .with_label(AzString::tr("azul-shell-participants"))
            .with_ratio(tiles_ratio),
    );

    let mut side: Vec<Dom> = Vec::with_capacity(2);
    if let Some(p) = side_panel.into_option() {
        side.push(
            Dom::create_div()
                .with_class(AzString::from_const_str(PANEL_CLASS))
                .with_css_props(part(GROW_COLUMN_BASE, &[]))
                .with_child(p),
        );
    }
    if let Some(d) = devices.into_option() {
        side.push(
            Dom::create_div()
                .with_ids_and_classes(id_and_class(&AzString::from_const_str(DEVICES_ID), DEVICES_CLASS))
                .with_css_props(part(CHROME_ROW_BASE, &look.drawer))
                .with_child(d),
        );
    }
    if !side.is_empty() {
        office.add_pane(
            ShellPane::create(
                AzString::from_const_str(SIDE_PANEL_ID),
                Dom::create_div()
                    .with_class(AzString::from_const_str(SIDE_CLASS))
                    .with_css_props(part(GROW_COLUMN_BASE, &[]))
                    .with_children(DomVec::from_vec(side)),
            )
            .with_kind(ShellPaneKind::Side)
            .with_label(AzString::tr("azul-shell-panel")),
        );
    }
    office
}

#[cfg(test)]
mod call_shell_tests {
    use azul_core::dom::IdOrClass;

    use super::*;
    use crate::widgets::{
        shells::fixtures::slot,
        themes::{theme_blocks::checks, theme_checks as tc, UiTheme},
    };

    fn full(tiles: usize) -> CallShell {
        let mut s = CallShell::create(DomVec::from_const_slice(&[]), slot())
            .with_header(slot())
            .with_side_panel(slot())
            .with_devices(slot());
        for _ in 0..tiles {
            s.add_tile(slot());
        }
        s
    }

    #[test]
    fn the_gallery_grows_its_columns_with_the_tiles() {
        assert_eq!(gallery_columns(0), 1);
        assert_eq!(gallery_columns(1), 1);
        assert_eq!(gallery_columns(2), 2);
        assert_eq!(gallery_columns(4), 2);
        assert_eq!(gallery_columns(5), 3);
        assert_eq!(gallery_columns(9), 3);
        assert_eq!(gallery_columns(10), 4);
        assert_eq!(gallery_columns(30), 4);
    }

    #[test]
    fn s10_is_a_tile_grid_beside_the_side_column_with_the_controls_as_the_footer() {
        let dom = full(3).with_theme(UiTheme::Flat).dom();
        let ids: Vec<String> = tc::nodes(&dom)
            .into_iter()
            .filter_map(|(_, n)| {
                n.root.get_ids_and_classes().as_ref().iter().find_map(|c| match c {
                    IdOrClass::Id(s) => Some(s.as_str().to_string()),
                    IdOrClass::Class(_) => None,
                })
            })
            .collect();
        assert_eq!(
            ids,
            vec!["shell-title", TILES_ID, SIDE_PANEL_ID, DEVICES_ID, "shell-status", CONTROLS_ID]
        );
        assert_eq!(tc::find_all(&dom, TILE_CLASS).len(), 3);
        let controls = tc::find(&dom, CONTROLS_CLASS).expect("controls");
        // A labelled group: the buttons in it are the app's, each a tab stop. A Toolbar would be one
        // stop with arrow keys between its items.
        assert_eq!(
            controls.root.get_accessibility_info().map(|i| (i.role, i.accessibility_name.as_ref().map(crate::engine_words::in_english))),
            Some((AccessibilityRole::Grouping, Some(String::from("Call controls"))))
        );
        // Three tiles: two columns, so every cell takes half the row.
        let cell = tc::find(&dom, TILE_CLASS).expect("a cell");
        let width = tc::resolve(cell, azul_css::props::property::CssPropertyType::Width, false, None);
        match width {
            Some(CssProperty::Width(w)) => {
                let pv = match w.get_property() {
                    Some(LayoutWidth::Px(pv)) => *pv,
                    other => panic!("{other:?}"),
                };
                assert!((pv.number.get() - 50.0).abs() < 0.01, "{pv:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// The gallery's cells are a share of the row including their padding (border-box). With the
    /// default content-box a cell of 50% and 4 px of padding on each side is wider than half the
    /// row. Two of them do not fit one line, and the gallery of two, three or four people wrapped
    /// to a single column. The filmstrip's cells keep the tile's own width (content-box).
    #[test]
    fn a_gallery_cell_counts_its_padding_in_its_share_of_the_row() {
        let sizing = |dom: &Dom, class: &str| {
            let cell = tc::find(dom, class).expect("a cell");
            tc::resolve(cell, azul_css::props::property::CssPropertyType::BoxSizing, false, None)
        };
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let gallery = full(3).with_theme(theme).dom();
            assert!(
                matches!(sizing(&gallery, TILE_CLASS), Some(CssProperty::BoxSizing(ref b)) if b.get_property() == Some(&LayoutBoxSizing::BorderBox)),
                "{theme:?}: {:?}",
                sizing(&gallery, TILE_CLASS)
            );
            let staged = full(3).with_stage(slot()).with_theme(theme).dom();
            let strip = tc::find(&staged, FILMSTRIP_CLASS).expect("the filmstrip");
            let cell = tc::find(strip, TILE_CLASS).expect("a filmstrip cell");
            let own = tc::resolve(cell, azul_css::props::property::CssPropertyType::BoxSizing, false, None);
            assert!(
                !matches!(own, Some(CssProperty::BoxSizing(ref b)) if b.get_property() == Some(&LayoutBoxSizing::BorderBox)),
                "{theme:?}: the filmstrip keeps the tile's own width: {own:?}"
            );
        }
    }

    /// The gallery's rows keep their tile's height and sit in the middle of the grid. The default
    /// `align-content: stretch` gave each row an equal share of a tall grid, with the tile at the top
    /// of its share and the rows far apart.
    #[test]
    fn the_gallery_rows_are_centered_and_not_stretched() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let gallery = full(5).with_theme(theme).dom();
            let grid = tc::find(&gallery, GRID_CLASS).expect("the grid");
            let align = tc::resolve(grid, azul_css::props::property::CssPropertyType::AlignContent, false, None);
            assert!(
                matches!(align, Some(CssProperty::AlignContent(ref a)) if a.get_property() == Some(&LayoutAlignContent::Center)),
                "{theme:?}: {align:?}"
            );
        }
    }

    /// A stage (a shared screen, the active speaker) shows large over a
    /// filmstrip of the other tiles - the speaker / presentation layout of a
    /// call - instead of an even gallery. The stage takes the room; every
    /// filmstrip cell keeps a fixed width, so its stream's size does not
    /// change with the number of people.
    #[test]
    fn a_stage_shows_large_over_a_filmstrip_of_the_tiles() {
        let dom = full(3).with_stage(slot()).with_theme(UiTheme::Flat).dom();
        assert!(tc::find(&dom, GRID_CLASS).is_none(), "no gallery beside a stage");
        let speaker = tc::find(&dom, SPEAKER_CLASS).expect("the speaker layout");
        let stage = tc::find(speaker, STAGE_CLASS).expect("the stage in it");
        let strip = tc::find(speaker, FILMSTRIP_CLASS).expect("the filmstrip in it");
        assert_eq!(tc::find_all(strip, TILE_CLASS).len(), 3, "every tile in the filmstrip");
        let grow = tc::resolve(
            stage,
            azul_css::props::property::CssPropertyType::FlexGrow,
            false,
            None,
        );
        assert!(
            matches!(grow, Some(CssProperty::FlexGrow(ref g)) if g.get_property().is_some_and(|g| g.inner.get() > 0.0)),
            "the stage takes the room: {grow:?}"
        );
        let cell = tc::find(strip, TILE_CLASS).expect("a cell");
        let width = tc::resolve(
            cell,
            azul_css::props::property::CssPropertyType::Width,
            false,
            None,
        );
        match width {
            Some(CssProperty::Width(w)) => match w.get_property() {
                Some(LayoutWidth::Px(pv)) => assert!(
                    (pv.number.get() - FILMSTRIP_CELL_PX as f32).abs() < 0.01,
                    "{pv:?}"
                ),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// Without a stage the tiles stay the even gallery.
    #[test]
    fn without_a_stage_the_tiles_are_the_gallery() {
        let dom = full(3).with_theme(UiTheme::Flat).dom();
        assert!(tc::find(&dom, GRID_CLASS).is_some());
        assert!(tc::find(&dom, STAGE_CLASS).is_none());
        assert!(tc::find(&dom, FILMSTRIP_CLASS).is_none());
    }

    /// A stage with nobody else (one person sharing a screen) is the stage
    /// alone, no empty filmstrip under it.
    #[test]
    fn a_stage_without_tiles_has_no_filmstrip() {
        let dom = full(0).with_stage(slot()).with_theme(UiTheme::Flat).dom();
        assert!(tc::find(&dom, STAGE_CLASS).is_some());
        assert!(tc::find(&dom, FILMSTRIP_CLASS).is_none());
    }

    #[test]
    fn s10_without_a_theme_follows_the_app_theme() {
        checks::assert_follows_the_app_theme(
            "call_shell",
            || full(2).dom(),
            |t: UiTheme| full(2).with_theme(t).dom(),
        );
    }
}
