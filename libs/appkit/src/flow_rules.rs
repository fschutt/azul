//! The rules of the FLOW editor that need no engine (plain Rust, tested without libazul): the
//! formatting quick-access vocabulary ([`Quick`]: its tags, icons and words), the size steps, the
//! heading cycle, and the canvas the text flows on ([`FlowOptions`] and the CSS of its three
//! boxes). `crate::flow` (feature `azul`) builds the widgets from them.
//!
//! Tags: a quick-access button's tag is `Quick::tag()`, always below [`TAG_LIMIT`], so an app
//! appends buttons of its own with tags from `TAG_LIMIT` upwards to the list this module's
//! `quick_access` returns, without a collision.

use crate::command_bar_rules::Command;

/// The tags of [`Quick`] are below this; an app's own quick-access tags start here.
pub const TAG_LIMIT: usize = 1000;

/// The sizes the size buttons step through, in half points (the unit the rich text model keeps:
/// 22 is 11 pt): Word's list of sizes.
pub static SIZES_HALF_POINTS: [u16; 17] = [16, 18, 20, 21, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 72, 96, 144];

/// The body size of the editors, half points: what a run without a size of its own has.
pub const BODY_HALF_POINTS: u16 = 22;

/// The size a step takes from `half_points` (0: the body's own): the next larger or smaller size
/// of [`SIZES_HALF_POINTS`] than the current one, held at both ends of the list. A size between
/// two listed ones steps to the neighbour in the direction asked.
#[must_use]
pub fn step_size(half_points: u16, up: bool) -> u16 {
    let current = if half_points == 0 { BODY_HALF_POINTS } else { half_points };
    let first = SIZES_HALF_POINTS[0];
    let last = SIZES_HALF_POINTS[SIZES_HALF_POINTS.len() - 1];
    if up {
        SIZES_HALF_POINTS
            .iter()
            .copied()
            .find(|size| *size > current)
            .unwrap_or(current.max(last))
    } else {
        SIZES_HALF_POINTS
            .iter()
            .rev()
            .copied()
            .find(|size| *size < current)
            .unwrap_or(current.min(first))
    }
}

/// The heading level the Heading button asks for from a block that is a heading of `level` (`None`:
/// not a heading): paragraph -> 1 -> 2 -> 3, and from 3 it asks for 3 again, which the editor's
/// toggle turns back into a paragraph.
#[must_use]
pub const fn heading_target(level: Option<u8>) -> u8 {
    match level {
        None => 1,
        Some(1) => 2,
        Some(_) => 3,
    }
}

/// A tool of a text: what a button of the ribbon, the rail or a phone's band, a row of a menu and a `/command` do to it. The one
/// list of the kit: an app says which of them its text allows, never how one looks, what it is called or what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    Undo,
    Redo,
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    SizeDown,
    SizeUp,
    Bullets,
    Numbers,
    Checklist,
    Heading,
    Quote,
    Outdent,
    Indent,
    /// The next ink of [`INKS`] for what is typed or selected (the automatic colour after the last).
    FontColor,
    /// The next marker of [`HIGHLIGHTS`] (none after the last).
    Highlight,
    Paste,
    Cut,
    Copy,
    Heading1,
    Heading2,
    Heading3,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    CodeBlock,
    Rule,
}

/// Every button, in the order the tags number them (a new button goes at the end: a tag is the position).
pub static QUICK_ALL: [Quick; 30] = [
    Quick::Undo,
    Quick::Redo,
    Quick::Bold,
    Quick::Italic,
    Quick::Underline,
    Quick::Strike,
    Quick::Code,
    Quick::SizeDown,
    Quick::SizeUp,
    Quick::Bullets,
    Quick::Numbers,
    Quick::Checklist,
    Quick::Heading,
    Quick::Quote,
    Quick::Outdent,
    Quick::Indent,
    Quick::FontColor,
    Quick::Highlight,
    Quick::Paste,
    Quick::Cut,
    Quick::Copy,
    Quick::Heading1,
    Quick::Heading2,
    Quick::Heading3,
    Quick::AlignLeft,
    Quick::AlignCenter,
    Quick::AlignRight,
    Quick::AlignJustify,
    Quick::CodeBlock,
    Quick::Rule,
];

/// The numbers of the kit's text commands in an app's table of `/commands` start here: an app's own are below.
pub const COMMANDS_FROM: usize = 1_000_000;

/// The inks a tap on the font colour button goes through, as red, green, blue: `None` is the theme's own text colour. Dark enough
/// for a white page and light enough for a dark one.
pub static INKS: [Option<(u8, u8, u8)>; 5] = [
    None,
    Some((0xc0, 0x39, 0x2b)),
    Some((0x1f, 0x6f, 0xb4)),
    Some((0x2f, 0x7d, 0x4f)),
    Some((0xb8, 0x6b, 0x00)),
];

/// The markers a tap on the highlight button goes through: `None` is no marker.
pub static HIGHLIGHTS: [Option<(u8, u8, u8)>; 4] = [
    None,
    Some((0xff, 0xf1, 0x76)),
    Some((0xa5, 0xd6, 0xa7)),
    Some((0x90, 0xca, 0xf9)),
];

/// What follows `current` in `cycle`: the first when `current` is the last, or none of them (a colour the document brought along).
#[must_use]
pub fn next_in(cycle: &[Option<(u8, u8, u8)>], current: Option<(u8, u8, u8)>) -> Option<(u8, u8, u8)> {
    match cycle.iter().position(|c| *c == current) {
        Some(at) => cycle.get(at + 1).or_else(|| cycle.first()).copied().flatten(),
        None => cycle.first().copied().flatten(),
    }
}

impl Quick {
    /// The tag the sidebar reports for this button (below [`TAG_LIMIT`]).
    #[must_use]
    pub fn tag(self) -> usize {
        QUICK_ALL.iter().position(|q| *q == self).unwrap_or(0)
    }

    /// The button a reported tag names; `None` for a tag of the app's own.
    #[must_use]
    pub fn of_tag(tag: usize) -> Option<Self> {
        QUICK_ALL.get(tag).copied()
    }

    /// The Material icon of the button.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Bold => "format_bold",
            Self::Italic => "format_italic",
            Self::Underline => "format_underlined",
            Self::Strike => "strikethrough_s",
            Self::Code => "code",
            Self::SizeDown => "text_decrease",
            Self::SizeUp => "text_increase",
            Self::Bullets => "format_list_bulleted",
            Self::Numbers => "format_list_numbered",
            Self::Checklist => "checklist",
            Self::Heading => "title",
            Self::Quote => "format_quote",
            Self::Outdent => "format_indent_decrease",
            Self::Indent => "format_indent_increase",
            Self::FontColor => "format_color_text",
            Self::Highlight => "format_color_fill",
            Self::Paste => "content_paste",
            Self::Cut => "content_cut",
            Self::Copy => "content_copy",
            Self::Heading1 => "looks_one",
            Self::Heading2 => "looks_two",
            Self::Heading3 => "looks_3",
            Self::AlignLeft => "format_align_left",
            Self::AlignCenter => "format_align_center",
            Self::AlignRight => "format_align_right",
            Self::AlignJustify => "format_align_justify",
            Self::CodeBlock => "data_object",
            Self::Rule => "horizontal_rule",
        }
    }

    /// The key of the button's name (its tooltip and its screen reader name) in appkit's resources.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Undo => "kit-flow-undo",
            Self::Redo => "kit-flow-redo",
            Self::Bold => "kit-flow-bold",
            Self::Italic => "kit-flow-italic",
            Self::Underline => "kit-flow-underline",
            Self::Strike => "kit-flow-strike",
            Self::Code => "kit-flow-code",
            Self::SizeDown => "kit-flow-size-down",
            Self::SizeUp => "kit-flow-size-up",
            Self::Bullets => "kit-flow-bullets",
            Self::Numbers => "kit-flow-numbers",
            Self::Checklist => "kit-flow-checklist",
            Self::Heading => "kit-flow-heading",
            Self::Quote => "kit-flow-quote",
            Self::Outdent => "kit-flow-outdent",
            Self::Indent => "kit-flow-indent",
            Self::FontColor => "kit-flow-font-color",
            Self::Highlight => "kit-flow-highlight",
            Self::Paste => "kit-flow-paste",
            Self::Cut => "kit-flow-cut",
            Self::Copy => "kit-flow-copy",
            Self::Heading1 => "kit-flow-heading-1",
            Self::Heading2 => "kit-flow-heading-2",
            Self::Heading3 => "kit-flow-heading-3",
            Self::AlignLeft => "kit-flow-align-left",
            Self::AlignCenter => "kit-flow-align-center",
            Self::AlignRight => "kit-flow-align-right",
            Self::AlignJustify => "kit-flow-align-justify",
            Self::CodeBlock => "kit-flow-code-block",
            Self::Rule => "kit-flow-rule",
        }
    }

    /// The keys the editor answers for the tool, as the tables of shortcuts write them; empty for a tool without keys.
    #[must_use]
    pub const fn keys(self) -> &'static str {
        match self {
            Self::Undo => "Mod+Z",
            Self::Redo => "Mod+Shift+Z",
            Self::Bold => "Mod+B",
            Self::Italic => "Mod+I",
            Self::Underline => "Mod+U",
            Self::Strike => "Mod+Shift+X",
            Self::Code => "Mod+E",
            Self::Bullets => "Mod+Shift+8",
            Self::Numbers => "Mod+Shift+7",
            Self::Checklist => "Mod+Shift+9",
            Self::Outdent => "Shift+Tab",
            Self::Indent => "Tab",
            Self::Paste => "Mod+V",
            Self::Cut => "Mod+X",
            Self::Copy => "Mod+C",
            Self::Heading1 => "Mod+1",
            Self::Heading2 => "Mod+2",
            Self::Heading3 => "Mod+3",
            Self::SizeDown
            | Self::SizeUp
            | Self::Heading
            | Self::Quote
            | Self::FontColor
            | Self::Highlight
            | Self::AlignLeft
            | Self::AlignCenter
            | Self::AlignRight
            | Self::AlignJustify
            | Self::CodeBlock
            | Self::Rule => "",
        }
    }

    /// What the tool is called after a slash in the command bar (`/bold`).
    #[must_use]
    pub const fn slash(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Underline => "underline",
            Self::Strike => "strike",
            Self::Code => "code",
            Self::SizeDown => "smaller",
            Self::SizeUp => "bigger",
            Self::Bullets => "bullets",
            Self::Numbers => "numbers",
            Self::Checklist => "checklist",
            Self::Heading => "heading",
            Self::Quote => "quote",
            Self::Outdent => "outdent",
            Self::Indent => "indent",
            Self::FontColor => "color",
            Self::Highlight => "highlight",
            Self::Paste => "paste",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Heading1 => "heading 1",
            Self::Heading2 => "heading 2",
            Self::Heading3 => "heading 3",
            Self::AlignLeft => "align left",
            Self::AlignCenter => "center",
            Self::AlignRight => "align right",
            Self::AlignJustify => "justify",
            Self::CodeBlock => "code block",
            Self::Rule => "line",
        }
    }

    /// The tool's row in an app's table of `/commands`: its name, icon, words and keys. [`Self::of_command`] finds the tool again.
    #[must_use]
    pub const fn command(self) -> Command {
        Command::new(self.slash(), COMMANDS_FROM + self as usize)
            .icon(self.icon())
            .title(self.key())
            .keys(self.keys())
            .keywords(match self {
                Self::Bold => &["strong"],
                Self::Italic => &["emphasis"],
                _ => &[],
            })
    }

    /// The tool a `/command` runs; `None` for a command of the app's own.
    #[must_use]
    pub fn of_command(action: usize) -> Option<Self> {
        Self::of_tag(action.checked_sub(COMMANDS_FROM)?)
    }

    /// Whether the button is a toggle that shows the caret's state (bold, a list, a quote) and
    /// not a plain action (undo, a size step, an indent).
    #[must_use]
    pub const fn is_toggle(self) -> bool {
        matches!(
            self,
            Self::Bold
                | Self::Italic
                | Self::Underline
                | Self::Strike
                | Self::Code
                | Self::Bullets
                | Self::Numbers
                | Self::Checklist
                | Self::Heading
                | Self::Quote
                | Self::FontColor
                | Self::Highlight
                | Self::Heading1
                | Self::Heading2
                | Self::Heading3
                | Self::AlignLeft
                | Self::AlignCenter
                | Self::AlignRight
                | Self::AlignJustify
                | Self::CodeBlock
        )
    }
}

/// The default list of the formatting quick access of a writing app's rail: undo at the top,
/// then the size, the emphasis, bold LAST (the nearest to the thumb).
pub static WRITER_QUICK: [Quick; 7] = [
    Quick::Undo,
    Quick::SizeDown,
    Quick::SizeUp,
    Quick::Underline,
    Quick::Italic,
    Quick::Bullets,
    Quick::Bold,
];

// ---- the canvas the text flows on ----

/// The box the page of the text stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlowPaper {
    /// The page IS the window: the text on the window's own ground in a column of a comfortable
    /// measure, no edge, no shadow (the default: a mobile Markdown editor, a notes page).
    #[default]
    Plain,
    /// A sheet of paper on a canvas under it: an edge, a shadow, the sheet's own width (the print
    /// layout's A4 sheets, a web sheet).
    Sheet,
}

/// What the canvas needs from the app. Plain data: the app owns every state.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowOptions {
    /// The DOM id of the scroller (an e2e script finds the canvas by it); empty for none.
    pub dom_id: String,
    /// A class of the page's box (the sheet): what a script selects one page by; empty for none.
    pub paper_class: String,
    /// What the page's box is.
    pub paper: FlowPaper,
    /// Declarations that go on the page's box: the paper's font, its ink.
    pub font_css: String,
    /// `Plain`: the widest the column of text is, px (0: the whole width). `Sheet`: the sheet's width.
    pub width: f32,
    /// The least height of the page's box, px (0: as tall as its text).
    pub min_height: f32,
    /// The room inside the page at each side, px (0: the default of the form factor).
    pub margin: f32,
    /// Room to leave under the last line, px: the keyboard's inset, so that the last line can be
    /// scrolled above it.
    pub lift: f32,
    /// Whether this is a phone's layout (narrower margins).
    pub phone: bool,
    /// Whether the document is blank: only then the page says where to write.
    pub blank: bool,
    /// What a blank page says ("Start writing..."), already in the window's language.
    pub placeholder: String,
    /// Whether the text takes the keyboard when it mounts: a desktop's yes, a phone's no (a tap
    /// in the text does, the soft keyboard covers half the screen).
    pub autofocus: bool,
}

impl Default for FlowOptions {
    fn default() -> Self {
        Self {
            dom_id: String::new(),
            paper_class: String::new(),
            paper: FlowPaper::Plain,
            font_css: String::new(),
            width: DEFAULT_MEASURE,
            min_height: 0.0,
            margin: 0.0,
            lift: 0.0,
            phone: false,
            blank: false,
            placeholder: String::new(),
            autofocus: false,
        }
    }
}

/// The widest a plain flow column is by default, px: about 70 characters of body text.
pub const DEFAULT_MEASURE: f32 = 760.0;

/// The room inside a plain page at each side on a phone, and on a desktop, px.
pub const MARGIN_PHONE: f32 = 20.0;
pub const MARGIN_DESKTOP: f32 = 40.0;

/// The most room under the last line the lift may ask for, px: no keyboard is taller than this
/// (a number that is not finite or is negative is none).
pub const LIFT_MAX: f32 = 900.0;

fn clean(px: f32) -> f32 {
    if px.is_finite() && px > 0.0 {
        px
    } else {
        0.0
    }
}

impl FlowOptions {
    /// The room inside the page at each side: the app's, else the form factor's default.
    #[must_use]
    pub fn margin_px(&self) -> f32 {
        let own = clean(self.margin);
        if own > 0.0 {
            own
        } else if self.phone {
            MARGIN_PHONE
        } else {
            MARGIN_DESKTOP
        }
    }

    /// The room under the last line, px: the page's margin and the lift (held to [`LIFT_MAX`]).
    #[must_use]
    pub fn bottom_px(&self) -> f32 {
        self.margin_px() + clean(self.lift).min(LIFT_MAX)
    }

    /// The scroller: a column that takes what its parent leaves and scrolls vertically. A sheet lies
    /// on a canvas of its own ground, a plain page on the window's.
    #[must_use]
    pub fn scroller_css(&self) -> String {
        let ground = match self.paper {
            FlowPaper::Plain => "system:background",
            FlowPaper::Sheet => "system:under-page-background",
        };
        let top = match self.paper {
            FlowPaper::Plain => 0.0,
            FlowPaper::Sheet => 18.0,
        };
        format!(
            "display: flex; flex-direction: column; align-items: center; flex-grow: 1; flex-shrink: 1; \
             min-height: 0px; min-width: 0px; overflow-y: auto; overflow-x: hidden; padding-top: {top}px; \
             background: {ground};"
        )
    }

    /// The page's box: the column of text (plain) or the sheet of paper.
    #[must_use]
    pub fn paper_css(&self) -> String {
        let margin = self.margin_px();
        let bottom = self.bottom_px();
        let font = self.font_css.trim();
        match self.paper {
            FlowPaper::Plain => {
                let max = if clean(self.width) > 0.0 {
                    format!(" max-width: {}px;", clean(self.width))
                } else {
                    String::new()
                };
                format!(
                    "display: flex; flex-direction: column; position: relative; flex-grow: 1; flex-shrink: 0; \
                     box-sizing: border-box; width: 100%;{max} min-height: {}px; padding: {margin}px {margin}px {bottom}px; \
                     color: system:text; {font}",
                    clean(self.min_height)
                )
            }
            // A sheet is paper of a fixed size, paginated by the app on the font size it gave the page: the system's text size is for the
            // chrome around it (the text under a plain page flows and follows it).
            FlowPaper::Sheet => format!(
                "display: block; position: relative; flex-shrink: 0; box-sizing: border-box; width: {}px; \
                 min-height: {}px; padding: {margin}px; margin-bottom: 16px; background: system:background; \
                 color: system:text; {font} border: 1px solid system:separator; \
                 box-shadow: 0px 1px 4px rgba(0, 0, 0, 0.25); --azul-text-scale-max: 1;",
                clean(self.width),
                clean(self.min_height)
            ),
        }
    }
}

#[cfg(test)]
#[path = "flow_rules_test.rs"]
mod flow_rules_test;
