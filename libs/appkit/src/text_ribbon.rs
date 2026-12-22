//! The buttons of a text, once for every program that has one (feature `azul`).
//!
//! An app says which tools its text allows ([`TextTools::create`]) and takes a press as its own command ([`RibbonCommand`]); the look, the
//! words, the pressed state, the order and the groups are here, and what a tool does to the text is [`crate::flow::press`]:
//!
//! - on a desktop the groups of the ribbon: [`TextTools::clipboard`], [`TextTools::font`], [`TextTools::paragraph`],
//!   [`TextTools::styles`], [`TextTools::undo`]; a group whose tools are all missing is not there;
//! - on a phone [`TextTools::bar`], the row of tools at the foot of a text, and [`TextTools::sheet`], the rest behind "More formatting";
//!   the rail's buttons are [`crate::flow::quick_access`];
//! - in the command bar the rows of [`Quick::command`].
//!
//! After a press the editor puts the caret, the selection and the keyboard back by itself: an app sets no focus for it.

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, RefAny, ToolbarOnEventCallbackType},
    dom::Dom,
    str::String as AzString,
    widgets::{ActionSheet, ActionSheetItem, RibbonButton, RibbonGroup, RibbonItem, RichTextEditorState, SidebarQuickState, Toolbar, ToolbarItem},
};

use crate::{
    flow::{quick_state, Quick},
    l10n::{label, t},
    pieces::ToolbarFit,
    ribbon::{button, column, group, icon_button, row, RibbonCommand},
};

/// The tools of a text without the ones an app has a better place for: the sizes are Writer's combo, the colours are buttons of their own.
pub static TEXT: [Quick; 20] = [
    Quick::Paste,
    Quick::Cut,
    Quick::Copy,
    Quick::Bold,
    Quick::Italic,
    Quick::Underline,
    Quick::Strike,
    Quick::Code,
    Quick::Bullets,
    Quick::Numbers,
    Quick::Checklist,
    Quick::Outdent,
    Quick::Indent,
    Quick::Heading1,
    Quick::Heading2,
    Quick::Heading3,
    Quick::Quote,
    Quick::CodeBlock,
    Quick::Undo,
    Quick::Redo,
];

/// The tools of a phone's row at the foot of a text, in its order: Undo first, as nothing else on the screen takes a slip back.
pub static BAR: [Quick; 8] = [
    Quick::Undo,
    Quick::Redo,
    Quick::Bold,
    Quick::Italic,
    Quick::Underline,
    Quick::Bullets,
    Quick::Numbers,
    Quick::Checklist,
];

/// The buttons of the text in `editor`.
pub struct TextTools<'a, C> {
    app: &'a RefAny,
    allow: &'a [Quick],
    command: Box<dyn Fn(Quick) -> C + 'a>,
    state: Box<dyn Fn(Quick) -> SidebarQuickState + 'a>,
    refused: Option<AzString>,
}

impl<'a, C: RibbonCommand> TextTools<'a, C> {
    /// The buttons for the tools in `allow`; a press runs `command` of the tool on `app`. `None`: no text is open, every button waits.
    #[must_use]
    pub fn create(app: &'a RefAny, allow: &'a [Quick], command: impl Fn(Quick) -> C + 'a, editor: Option<&'a RichTextEditorState>) -> Self {
        Self { app, allow, command: Box::new(command), state: Box::new(move |tool| quick_state(tool, editor)), refused: None }
    }

    /// The state of the tools when it is not the caret's: AzShow's boxes are formatted as a whole too.
    #[must_use]
    pub fn with_state(mut self, state: impl Fn(Quick) -> SidebarQuickState + 'a) -> Self {
        self.state = Box::new(state);
        self
    }

    /// Why no tool can be used now, a key of the resources ("No page open"): every button is grey and says so.
    #[must_use]
    pub fn with_refused(mut self, reason: Option<&str>) -> Self {
        self.refused = reason.map(label);
        self
    }

    fn allowed(&self, tools: &[Quick]) -> Vec<Quick> {
        tools.iter().copied().filter(|tool| self.allow.contains(tool)).collect()
    }

    /// Why this one tool cannot be used: the app's reason for all of them, or that there is nothing to undo.
    fn refusal(&self, tool: Quick) -> Option<AzString> {
        if self.refused.is_some() {
            return self.refused.clone();
        }
        match (tool, (self.state)(tool)) {
            (Quick::Undo, SidebarQuickState::Disabled) => Some(label("kit-flow-nothing-to-undo")),
            (Quick::Redo, SidebarQuickState::Disabled) => Some(label("kit-flow-nothing-to-redo")),
            _ => None,
        }
    }

    fn on(&self, tool: Quick) -> bool {
        (self.state)(tool) == SidebarQuickState::On
    }

    /// The tool as an icon alone; its words are its name and its tooltip.
    fn icon(&self, tool: Quick) -> RibbonItem {
        let item = icon_button(self.app, tool.icon(), tool.key(), (self.command)(tool), self.on(tool));
        match (item, self.refusal(tool)) {
            (RibbonItem::SmallButton(button), Some(reason)) => RibbonItem::SmallButton(button.with_disabled(reason)),
            (item, _) => item,
        }
    }

    /// The tool with its words.
    fn words(&self, tool: Quick) -> RibbonButton {
        let mut item = button(self.app, tool.icon(), tool.key(), (self.command)(tool));
        if tool.is_toggle() {
            item = item.with_toggled(self.on(tool));
        }
        match self.refusal(tool) {
            Some(reason) => item.with_disabled(reason),
            None => item,
        }
    }

    fn icons(&self, tools: &[Quick]) -> Vec<RibbonItem> {
        self.allowed(tools).into_iter().map(|tool| self.icon(tool)).collect()
    }

    fn named(&self, tools: &[Quick]) -> Vec<RibbonItem> {
        self.allowed(tools).into_iter().map(|tool| RibbonItem::SmallButton(self.words(tool))).collect()
    }

    /// Paste, and beside it Cut, Copy and what the app adds (`more`).
    #[must_use]
    pub fn clipboard(&self, more: Vec<RibbonItem>) -> Option<RibbonGroup> {
        let mut items: Vec<RibbonItem> = self.allowed(&[Quick::Paste]).into_iter().map(|tool| RibbonItem::LargeButton(self.words(tool))).collect();
        let mut beside = self.named(&[Quick::Cut, Quick::Copy]);
        beside.extend(more);
        if !beside.is_empty() {
            items.push(column(beside));
        }
        titled("kit-flow-group-clipboard", items)
    }

    /// The font: `above` is the app's own row (Writer's family and size), under it the formats, the size steps, the colours and the app's
    /// own buttons (`more`: the colours of AzShow's theme).
    #[must_use]
    pub fn font(&self, above: Vec<RibbonItem>, more: Vec<RibbonItem>) -> Option<RibbonGroup> {
        let formats = self.icons(&[Quick::Bold, Quick::Italic, Quick::Underline, Quick::Strike, Quick::Code]);
        let mut looks = self.icons(&[Quick::SizeUp, Quick::SizeDown, Quick::FontColor, Quick::Highlight]);
        looks.extend(more);
        let rows = match (above.is_empty(), looks.is_empty()) {
            (false, _) => vec![above, formats.into_iter().chain(looks).collect()],
            (true, false) => vec![formats, looks],
            // with nothing under it a long row stands in two: bold, italic and underline over the rest
            (true, true) => {
                let mut formats = formats;
                let rest = formats.split_off(formats.len().min(3));
                vec![formats, rest]
            }
        };
        titled("kit-flow-group-font", stacked(rows))
    }

    /// The paragraph: the lists and the indent, the alignment, and under them the app's own row (`below`).
    #[must_use]
    pub fn paragraph(&self, below: Vec<RibbonItem>) -> Option<RibbonGroup> {
        let mut lists = self.icons(&[Quick::Bullets, Quick::Numbers, Quick::Checklist]);
        let indent = self.icons(&[Quick::Outdent, Quick::Indent]);
        let align = self.icons(&[Quick::AlignLeft, Quick::AlignCenter, Quick::AlignRight, Quick::AlignJustify]);
        let rows = if align.is_empty() && below.is_empty() {
            vec![lists, indent]
        } else {
            lists.extend(indent);
            vec![lists, align, below]
        };
        titled("kit-flow-group-paragraph", stacked(rows)).map(|group| group.with_icon(label("format_list_bulleted")))
    }

    /// The headings, the quote and the code block, with their words.
    #[must_use]
    pub fn styles(&self) -> Option<RibbonGroup> {
        let items = self.named(&[Quick::Heading1, Quick::Heading2, Quick::Heading3, Quick::Quote, Quick::CodeBlock]);
        titled("kit-flow-group-styles", items).map(|group| group.with_icon(label("style")))
    }

    /// Undo and Redo, and what the app adds before them (`before`: Find, Replace).
    #[must_use]
    pub fn undo(&self, before: Vec<RibbonItem>) -> Option<RibbonGroup> {
        let steps = self.named(&[Quick::Undo, Quick::Redo]);
        let columns = [before, steps].into_iter().filter(|items| !items.is_empty()).map(column).collect();
        titled("kit-flow-group-editing", columns)
    }

    /// A phone's row of tools at the foot of a text; `more` are the app's own at its end (a link). The app's `on_event` hands the press to
    /// [`bar_tool`]; a tool without room is behind the row's own menu.
    #[must_use]
    pub fn bar(&self, more: Vec<ToolbarItem>, fit: &ToolbarFit, app: RefAny, on_event: ToolbarOnEventCallbackType) -> Dom {
        let mut items: Vec<ToolbarItem> = self
            .allowed(&BAR)
            .into_iter()
            .map(|tool| {
                let id = AzString::from(tool.slash());
                let item = if tool.is_toggle() {
                    ToolbarItem::create_toggle(id, label(tool.key()), AzString::from(tool.icon()), self.on(tool))
                } else {
                    ToolbarItem::create_button(id, label(tool.key()), AzString::from(tool.icon()))
                };
                match self.refusal(tool) {
                    Some(reason) => item.with_disabled(reason),
                    None => item,
                }
            })
            .collect();
        items.extend(more);
        fit.apply(Toolbar::create(label("kit-flow-formatting")).with_items(items)).with_on_event(app, on_event).dom()
    }

    /// The tools that are not on a phone's screen already (`shown`), as the sheet behind "More formatting". The app's `on_event` finds the
    /// tool of a row with [`Quick::of_tag`].
    #[must_use]
    pub fn sheet(&self, shown: &[Quick], on_event: ActionSheetOnEventCallbackType) -> Dom {
        let sheet = ActionSheet::create().with_title(t("kit-flow-formatting"), String::new()).with_open(true).with_on_event(self.app.clone(), on_event);
        let row = |tool: Quick| ActionSheetItem::create(label(tool.key()), tool.icon(), tool.tag());
        self.rest(shown).into_iter().fold(sheet, |sheet, tool| sheet.with_item(row(tool))).dom()
    }

    /// The allowed tools that are not in `shown` and can be used now, in the app's order.
    fn rest(&self, shown: &[Quick]) -> Vec<Quick> {
        self.allow.iter().copied().filter(|tool| !shown.contains(tool) && self.refusal(*tool).is_none()).collect()
    }
}

/// The tool of a phone's row whose item was pressed; `None` for an item of the app's own.
#[must_use]
pub fn bar_tool(id: &str) -> Option<Quick> {
    BAR.iter().copied().find(|tool| tool.slash() == id)
}

/// The rows that hold something, one over the other.
fn stacked(rows: Vec<Vec<RibbonItem>>) -> Vec<RibbonItem> {
    let rows: Vec<RibbonItem> = rows.into_iter().filter(|items| !items.is_empty()).map(row).collect();
    if rows.is_empty() {
        rows
    } else {
        vec![column(rows)]
    }
}

fn titled(name: &str, items: Vec<RibbonItem>) -> Option<RibbonGroup> {
    (!items.is_empty()).then(|| group(name, items))
}

/// A tab with the groups that are there.
#[must_use]
pub fn with_groups(tab: azul::widgets::RibbonTab, groups: Vec<Option<RibbonGroup>>) -> azul::widgets::RibbonTab {
    groups.into_iter().flatten().fold(tab, azul::widgets::RibbonTab::with_group)
}

#[cfg(test)]
#[path = "text_ribbon_test.rs"]
mod text_ribbon_test;
