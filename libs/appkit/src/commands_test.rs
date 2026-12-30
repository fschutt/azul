//! What a list of commands looks like in a window: the button, the "...", the names a scene asks for.

use azul::{
    dom::NodeType,
    menu::{MenuItem, MenuItemState},
    option::OptionCoreMenuCallback,
    prelude::*,
};

use super::{bar, choice, icon_only, menu_of, offered, on, picker, sheet, switch, Choice, Command, CommandHost, Commands, Held, Opened, OpenedBy, Place};

#[derive(Default)]
struct Host {
    phone: bool,
    forbidden: Option<u8>,
    opened: Option<Opened<u8>>,
}

impl CommandHost for Host {
    type Act = u8;
    fn phone(&self) -> bool {
        self.phone
    }
    fn opened(&self) -> Option<&Opened<u8>> {
        self.opened.as_ref()
    }
    fn set_opened(&mut self, opened: Option<Opened<u8>>) {
        self.opened = opened;
    }
    fn refused(&self, act: &u8) -> Held {
        if self.forbidden == Some(*act) { Held::Because(String::from("Only an owner")) } else { Held::No }
    }
    fn run(_: &mut RefAny, _: &mut CallbackInfo, _: u8) -> Update {
        Update::RefreshDom
    }
}

fn server() -> Commands<u8> {
    Commands::of("server-1", "Mail server")
        .main(Command::new("server-check", "Check", "refresh", 1))
        .with(Command::new("server-change", "Change", "edit", 2))
        .danger(Command::new("server-remove", "Remove", "delete", 3))
}

fn find<'a>(dom: &'a Dom, id: &str) -> Option<&'a Dom> {
    if dom.root.has_id(id) {
        return Some(dom);
    }
    dom.children.as_slice().iter().find_map(|child| find(child, id))
}

/// The words of `dom` in their order. An icon has none: it holds an empty text, the place of its glyph.
fn texts(dom: &Dom) -> Vec<String> {
    if matches!(dom.root.node_type, NodeType::Icon(_)) {
        return Vec::new();
    }
    let own = dom.root.node_type.get_text().into_option().map(|text| text.as_str().to_string());
    own.into_iter().chain(dom.children.as_slice().iter().flat_map(texts)).collect()
}

#[test]
fn a_card_shows_one_button_and_the_dots() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(Host::default());
    let dom = bar::<Host>(&app, &server(), Place::Card);
    assert!(find(&dom, "server-check").is_some());
    assert!(find(&dom, "server-1-more").is_some());
    assert!(find(&dom, "server-remove").is_none(), "what takes something away is behind the dots");
    let words = texts(&dom);
    assert!(words.iter().any(|word| word == "Check") && !words.iter().any(|word| word == "Remove" || word == "Change"), "{words:?}");
}

#[test]
fn a_row_that_opens_itself_has_only_the_dots() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(Host::default());
    let dom = bar::<Host>(&app, &server(), Place::Row);
    assert!(find(&dom, "server-check").is_none());
    assert!(find(&dom, "server-1-more").is_some());
    let nothing = bar::<Host>(&app, &Commands::of("server-1", "Mail server"), Place::Row);
    assert!(find(&nothing, "server-1-more").is_none(), "no menu without an entry");
    let one = bar::<Host>(&app, &Commands::of("server-1", "Mail server").with(Command::new("server-open", "Open", "open_in_new", 1)), Place::Row);
    assert!(find(&one, "server-open").is_some() && find(&one, "server-1-more").is_none(), "a menu with one entry is a button");
    let danger = bar::<Host>(&app, &Commands::of("server-1", "Mail server").danger(Command::new("server-remove", "Remove", "delete", 1)), Place::Row);
    assert!(find(&danger, "server-remove").is_none() && find(&danger, "server-1-more").is_some(), "what takes something away is no button");
}

#[test]
fn a_held_command_stays_in_the_menu_and_says_why() {
    let app = RefAny::new(Host { forbidden: Some(3), ..Host::default() });
    let list = Commands::of("server-1", "Mail server")
        .with(Command::new("server-change", "Change", "edit", 2).held_while(true, "It is being set up."))
        .danger(Command::new("server-remove", "Remove", "delete", 3));
    let menu = menu_of::<Host>(&app, &list.whole_menu());
    let entries: Vec<(String, bool)> = menu
        .items
        .as_slice()
        .iter()
        .filter_map(|item| match item {
            MenuItem::String(entry) => Some((entry.label.as_str().to_string(), entry.menu_item_state == MenuItemState::Greyed && matches!(entry.callback, OptionCoreMenuCallback::None))),
            MenuItem::Separator | MenuItem::BreakLine => None,
        })
        .collect();
    assert_eq!(entries, [(String::from("Change (It is being set up)"), true), (String::from("Remove (Only an owner)"), true)]);
}

#[test]
fn everything_the_list_has_can_be_asked_for_by_name() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(Host::default());
    let mut names = offered(&bar::<Host>(&app, &server(), Place::Card));
    names.sort();
    assert_eq!(names, ["server-change", "server-check", "server-remove"]);
}

#[test]
fn a_window_opens_a_menu_and_a_phone_the_sheet() {
    let desktop = RefAny::new(Host::default());
    assert!(on::<Host>(Dom::create_div(), &desktop, &server()).root.has_context_menu());
    let phone = RefAny::new(Host { phone: true, ..Host::default() });
    let row = on::<Host>(Dom::create_div(), &phone, &server());
    assert!(!row.root.has_context_menu());
    assert!(row.root.callbacks.as_slice().iter().any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::LongPress)));
}

#[test]
fn the_sheet_of_the_dots_leaves_out_the_button_beside_them() {
    let host = Host { phone: true, opened: Some(Opened { list: server(), by: OpenedBy::Dots }), ..Host::default() };
    let app = RefAny::new(());
    let words = texts(&sheet::<Host>(&host, &app).expect("a sheet is open"));
    assert_eq!(words, ["Mail server", "Change", "Remove"]);
    let host = Host { opened: Some(Opened { list: server(), by: OpenedBy::Thing }), ..host };
    let words = texts(&sheet::<Host>(&host, &app).expect("a sheet is open"));
    assert_eq!(words, ["Mail server", "Check", "Change", "Remove"]);
    assert!(sheet::<Host>(&Host::default(), &app).is_none());
}

#[test]
fn what_the_person_may_not_do_is_held() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let app = RefAny::new(Host { forbidden: Some(1), ..Host::default() });
    let dom = bar::<Host>(&app, &server(), Place::Card);
    let button = find(&dom, "server-check").expect("it stays where it is");
    assert!(button.root.has_class("__azul-native-button-disabled"));
}

#[test]
fn a_choice_offers_each_of_its_lines_and_a_switch_has_its_id() {
    let app = RefAny::new(Host::default());
    let options = [Choice::new("ask-zone", "Zone", 1), Choice::new("ask-public", "Public", 2)];
    let dom = choice::<Host>(&app, "ask", "Ask", &options, Some(0));
    assert_eq!(offered(&dom), ["ask-zone", "ask-public"]);
    assert!(texts(&dom).iter().any(|word| word == "Public"), "two short words are segments");
    let open = choice::<Host>(&app, "ask", "Ask", &options, None);
    assert!(texts(&open).iter().any(|word| word == "Ask"), "nothing is chosen: the question stands there");
    assert!(find(&switch::<Host>(&app, "auto", "Auto", true, 4), "auto").is_some());
}

#[test]
fn an_icon_alone_says_no_words_and_keeps_its_id() {
    let app = RefAny::new(Host::default());
    let dom = icon_only::<Host>(&app, &Command::new("copy", "Copy", "content_copy", 1));
    assert!(find(&dom, "copy").is_some());
}

#[test]
fn a_picker_says_what_is_chosen_and_offers_the_others() {
    let app = RefAny::new(Host::default());
    let list = Commands::of("board", "Dashboard")
        .with(Command::new("board-one", "One", "dashboard", 1).marked(true))
        .with(Command::new("board-two", "Two", "dashboard", 2).marked(false))
        .line()
        .with(Command::new("board-new", "New", "add", 3))
        .group("Every", vec![Command::new("every-10", "10 s", "timer", 4).marked(false), Command::new("every-30", "30 s", "timer", 5).marked(true)]);
    let dom = picker::<Host>(&app, "One", &list);
    assert!(texts(&dom).iter().any(|word| word == "One"));
    assert!(!texts(&dom).iter().any(|word| word == "Two"), "the others are in the menu");
    assert_eq!(offered(&dom), ["board-one", "board-two", "board-new", "every-10", "every-30"]);
    let host = Host { phone: true, opened: Some(Opened { list, by: OpenedBy::Thing }), ..Host::default() };
    let words = texts(&sheet::<Host>(&host, &app).expect("a sheet is open"));
    assert!(words.iter().any(|word| word == "Every: 30 s"), "a sheet has no menu in a menu: {words:?}");
}
