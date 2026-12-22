//! Every id AzShow puts on a node, with the app's prefix (`__azshow_`, as
//! the widgets carry `__azul_`; user ruling 2026-10-02), each spelled ONCE
//! here. Scripts find the nodes by them (`#__azshow_canvas`).

use azul::str::String as AzString;

/// The band's deck title line.
pub const TITLE: AzString = AzString::from_const_str("__azshow_title");
/// The band of the File tab: where the person is, the title, the buttons, the search line.
pub const BAND: AzString = AzString::from_const_str("__azshow_band");
/// The slide on the canvas (File > Export takes its picture).
pub const SLIDE: AzString = AzString::from_const_str("__azshow_slide");
/// The canvas's scroll box.
pub const CANVAS: AzString = AzString::from_const_str("__azshow_canvas");
/// The notes field.
pub const NOTES: AzString = AzString::from_const_str("__azshow_notes");
/// The window's frame: the sidebar, the ribbon, the slide, the status bar.
pub const FRAME: AzString = AzString::from_const_str("__azshow_frame");
/// The ribbon (the tab row and the band of the tab).
pub const RIBBON: AzString = AzString::from_const_str("__azshow_ribbon");
/// The sidebar.
pub const SIDEBAR: AzString = AzString::from_const_str("__azshow_sidebar");
/// The column (or grid) of slide thumbnails beside or under the slide.
pub const THUMBS: AzString = AzString::from_const_str("__azshow_thumbs");
/// The pane that comes on demand: the notes, a Find.
pub const PANE: AzString = AzString::from_const_str("__azshow_pane");
/// The pane's close button.
pub const PANE_CLOSE: AzString = AzString::from_const_str("__azshow_pane_close");
/// The column of the notes pages on the notes page view.
pub const NOTES_PAGE: AzString = AzString::from_const_str("__azshow_notes_page");

/// One page of the File pages (`backstage::backstage`): `__azshow_backstage-info`, `__azshow_backstage-export`, ...
#[must_use]
pub fn backstage_page(name: &str) -> AzString {
    AzString::from(format!("__azshow_backstage-{}", name.to_lowercase().replace(' ', "-")))
}

/// The scroll box of the flow view; its document is `flow_view::HOST_ID`, a block of it `<that>-<block>`.
pub const FLOW: AzString = AzString::from_const_str("__azshow_flow-canvas");

/// The bubble of object `element` in the flow view.
#[must_use]
pub fn bubble(element: u64) -> String {
    format!("__azshow_bubble{element}")
}

/// The organizing view: the endless column of slides.
pub const SORTER: AzString = AzString::from_const_str("__azshow_sorter");
/// The plus at the end of the organizing view's column.
pub const SORTER_ADD: AzString = AzString::from_const_str("__azshow_sorter_add");
/// The line where the title of a section is typed (over the slides).
pub const SECTION_NAME: AzString = AzString::from_const_str("__azshow_section-name");

/// The prefix of a text box's ids: `__azshow_tb<element>` is its host (the
/// contenteditable root), `__azshow_tb<element>-<paragraph>` a paragraph.
pub const TEXT_PREFIX: &str = "__azshow_tb";

/// The prefix of an element's box in the show and in a preview:
/// `__azshow_el<element>`. A stable identity per object, so a rebuild per
/// frame of a transition or a build matches every box to itself (and never
/// one slide's title to the next slide's).
pub const ELEMENT_PREFIX: &str = "__azshow_el";

/// The show's stage: the slide's box on the black screen.
pub const STAGE: AzString = AzString::from_const_str("__azshow_stage");
/// The cross that ends the show on a phone.
pub const SHOW_END: AzString = AzString::from_const_str("__azshow_show-end");
/// The layer of the slide going out during a transition.
pub const LAYER_FROM: AzString = AzString::from_const_str("__azshow_layer_from");
/// The layer of the slide on screen (the one coming in during a transition).
pub const LAYER_TO: AzString = AzString::from_const_str("__azshow_layer_to");

/// The class of a shape's SVG picture (a triangle, an arrow ...).
pub const SHAPE_SVG_CLASS: &str = "__azshow_shape_svg";
