//! The buttons of a text: what an app allows is there and nothing else, in one order, with the caret's state.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, Update},
    widgets::{RichTextDoc, RichTextEditorState},
};

use super::*;

struct Press(#[allow(dead_code)] Quick);

extern "C" fn on_press(_: RefAny, _: CallbackInfo) -> Update {
    Update::DoNothing
}

impl RibbonCommand for Press {
    fn click_data(self, app: &RefAny) -> RefAny {
        app.clone()
    }

    fn on_click() -> ButtonOnClickCallbackType {
        on_press
    }
}

/// The buttons of an item, from the left and from the top.
fn buttons(item: &RibbonItem) -> Vec<RibbonButton> {
    match item {
        RibbonItem::LargeButton(button) | RibbonItem::SmallButton(button) => vec![button.clone()],
        RibbonItem::Row(row) => row.items.as_slice().iter().flat_map(buttons).collect(),
        RibbonItem::Column(column) => column.items.as_slice().iter().flat_map(buttons).collect(),
        _ => Vec::new(),
    }
}

fn icons(group: Option<RibbonGroup>) -> Vec<String> {
    group.map(|group| group.items.as_slice().iter().flat_map(buttons).map(|button| button.icon.as_str().to_string()).collect()).unwrap_or_default()
}

fn editor(markdown: &str) -> RichTextEditorState {
    RichTextEditorState::create(RichTextDoc::create_from_markdown(markdown))
}

#[test]
fn a_group_holds_the_allowed_tools_in_the_kits_order_and_goes_when_it_is_empty() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let allow = [Quick::Bullets, Quick::Italic, Quick::Bold, Quick::Undo];
    let tools = TextTools::create(&app, &allow, Press, None);
    assert_eq!(icons(tools.font(Vec::new(), Vec::new())), ["format_bold", "format_italic"]);
    assert_eq!(icons(tools.paragraph(Vec::new())), ["format_list_bulleted"]);
    assert_eq!(icons(tools.undo(Vec::new())), ["undo"]);
    assert!(tools.clipboard(Vec::new()).is_none());
    assert!(tools.styles().is_none());
}

#[test]
fn every_tool_of_a_text_has_its_place_in_one_group() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let all: Vec<Quick> = crate::flow::QUICK_ALL.iter().copied().filter(|tool| !matches!(tool, Quick::Heading | Quick::Rule)).collect();
    let tools = TextTools::create(&app, &all, Press, None);
    let mut shown: Vec<String> = [tools.clipboard(Vec::new()), tools.font(Vec::new(), Vec::new()), tools.paragraph(Vec::new()), tools.styles(), tools.undo(Vec::new())]
        .into_iter()
        .flat_map(icons)
        .collect();
    let mut wanted: Vec<String> = all.iter().map(|tool| tool.icon().to_string()).collect();
    shown.sort();
    wanted.sort();
    assert_eq!(shown, wanted);
}

#[test]
fn a_group_with_one_kind_of_tools_stands_in_two_rows() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let tools = TextTools::create(&app, &TEXT, Press, None);
    let rows = |group: Option<RibbonGroup>| match group.expect("a group").items.as_slice() {
        [RibbonItem::Column(column)] => column.items.as_slice().iter().map(|row| buttons(row).len()).collect::<Vec<_>>(),
        _ => panic!("one column"),
    };
    assert_eq!(rows(tools.font(Vec::new(), Vec::new())), [3, 2], "bold, italic and underline over strikethrough and code");
    assert_eq!(rows(tools.paragraph(Vec::new())), [3, 2], "the lists over the indent");
}

#[test]
fn a_button_shows_what_the_caret_stands_in_and_undo_says_why_it_waits() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let on_a_list = editor("- one");
    let tools = TextTools::create(&app, &TEXT, Press, Some(&on_a_list));
    let of = |group: Option<RibbonGroup>, icon: &str| {
        group.into_iter().flat_map(|group| group.items.as_slice().iter().flat_map(buttons).collect::<Vec<_>>()).find(|button| button.icon.as_str() == icon)
    };
    let pressed = |icon: &str| of(tools.paragraph(Vec::new()), icon).map(|button| button.toggled);
    assert_eq!(pressed("format_list_bulleted"), Some(true));
    assert_eq!(pressed("format_list_numbered"), Some(false));
    let undo = of(tools.undo(Vec::new()), "undo").expect("Undo");
    assert!(!undo.disabled_reason.as_str().is_empty());
    let paste = of(tools.clipboard(Vec::new()), "content_paste").expect("Paste");
    assert!(paste.disabled_reason.as_str().is_empty());
}

#[test]
fn the_window_is_built_again_when_a_button_shows_something_else() {
    use azul::callbacks::Update;
    let text = editor("one\n\n- two");
    let mut on_the_list = text.clone();
    on_the_list.caret_block = 1;
    assert_eq!(crate::flow::after_change(&text, &on_the_list), Update::RefreshDom, "the list button is pressed now");
    let mut further = text.clone();
    further.caret_byte = 2;
    assert_eq!(crate::flow::after_change(&text, &further), Update::DoNothing, "the caret went on in the same line");
}

#[test]
fn with_no_text_open_every_button_says_why() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let tools = TextTools::create(&app, &TEXT, Press, None).with_refused(Some("kit-flow-nothing-to-undo"));
    for group in [tools.clipboard(Vec::new()), tools.font(Vec::new(), Vec::new()), tools.paragraph(Vec::new()), tools.styles(), tools.undo(Vec::new())] {
        for button in group.into_iter().flat_map(|group| group.items.as_slice().iter().flat_map(buttons).collect::<Vec<_>>()) {
            assert!(!button.disabled_reason.as_str().is_empty(), "{}", button.icon.as_str());
        }
    }
}

#[test]
fn a_phones_sheet_has_what_the_screen_leaves_out_and_nothing_that_waits() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(());
    let text = editor("one");
    let tools = TextTools::create(&app, &TEXT, Press, Some(&text));
    let rest = tools.rest(&[Quick::Bold, Quick::Italic]);
    assert!(!rest.contains(&Quick::Bold) && !rest.contains(&Quick::Undo), "{rest:?}");
    assert_eq!(rest.len(), TEXT.len() - 4, "without the two on the screen, Undo and Redo");
}

#[test]
fn a_press_on_a_phones_row_finds_its_tool_again() {
    for tool in BAR {
        assert_eq!(bar_tool(tool.slash()), Some(tool));
    }
    assert_eq!(bar_tool("link"), None);
    assert_eq!(BAR[0], Quick::Undo);
}

#[test]
fn a_command_of_the_bar_finds_its_tool_again() {
    for tool in crate::flow::QUICK_ALL {
        let command = tool.command();
        assert_eq!(Quick::of_command(command.action), Some(tool), "{}", command.name);
        assert!(!command.is_builtin());
    }
    assert_eq!(Quick::of_command(0), None);
    assert_eq!(Quick::of_command(crate::command_bar::ACTION_HELP), None);
    let rows: Vec<_> = crate::flow::QUICK_ALL.iter().map(|tool| tool.command()).collect();
    assert_eq!(crate::command_bar_rules::check(&rows), Vec::<String>::new());
}

#[test]
fn redo_stands_behind_undo_only_while_there_is_a_step_to_do_again() {
    use crate::flow::with_redo;
    let rail = [Quick::Undo, Quick::Bold];
    assert_eq!(with_redo(&rail, SidebarQuickState::Disabled), rail);
    assert_eq!(with_redo(&rail, SidebarQuickState::Plain), [Quick::Undo, Quick::Redo, Quick::Bold]);
}
