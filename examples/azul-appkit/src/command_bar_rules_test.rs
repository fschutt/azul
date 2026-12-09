//! The rules of the one search and command bar: reading a line, ranking commands, the keys, the caps.

use super::*;

static COMMANDS: [Command; 8] = [
    Command::new("bold", 1).title("Bold").keys("Mod+B").keywords(&["strong"]),
    Command::new("border", 2).title("Border"),
    Command::new("fill", 3).title("Fill color"),
    Command::new("fill green", 4).title("Fill green"),
    Command::new("goto", 5).title("Go to a cell").args(Args::Required("<cell>")),
    Command::new("heading", 6).title("Heading").args(Args::Choice(&["1", "2", "3"])),
    Command::new("exit", 7).title("Close the window").aliases(&["quit"]),
    Command::new("resize", 8).title("Größe ändern").args(Args::Optional("<percent>")),
];

/// The registry of the table and the built-ins, without the keys page.
fn ctx() -> Ctx<'static> {
    Ctx::plain(Registry::new(&COMMANDS, false, DEFAULT_MAX_COMMANDS))
}

/// The names of the commands a typed text lists, in order.
fn listed(typed: &str) -> Vec<&'static str> {
    let ctx = ctx();
    filter(&ctx, typed, &BTreeMap::new(), 100)
        .iter()
        .map(|hit| ctx.registry.get(hit.index).map_or("", |c| c.name))
        .collect()
}

#[test]
fn the_first_character_decides_between_search_and_command() {
    assert_eq!(parse(""), Line::Empty);
    assert_eq!(parse("budget"), Line::Search("budget"));
    assert_eq!(parse("a/b"), Line::Search("a/b"), "a slash later in the text is text");
    assert_eq!(parse("/"), Line::Command(""));
    assert_eq!(parse("/bold"), Line::Command("bold"));
    assert_eq!(parse("/  fill green"), Line::Command("fill green"), "spaces after the slash are no part of the name");
    assert_eq!(parse(" /bold"), Line::Search(" /bold"), "only the very first character counts");
    assert_eq!(mode_of("/x"), Mode::Command);
    assert_eq!(mode_of("x"), Mode::Search);
    assert_eq!(mode_of(""), Mode::Search);
}

#[test]
fn two_slashes_search_for_text_that_starts_with_a_slash() {
    assert_eq!(parse("//usr/bin"), Line::Search("/usr/bin"));
    assert_eq!(parse("//"), Line::Search("/"));
    assert_eq!(mode_of("//usr"), Mode::Search);
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("//usr", &ctx);
    assert_eq!(bar.needle(), "/usr");
    assert!(!bar.popup_open());
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Step { forward: true });
}

#[test]
fn folding_drops_case_and_accents() {
    assert_eq!(fold("Äpfel"), "apfel");
    assert_eq!(fold("Straße"), "strasse");
    assert_eq!(fold("Çà"), "ca");
    assert_eq!(norm("  Fill   GREEN "), "fill green");
}

#[test]
fn a_cut_line_is_cut_at_a_character_and_says_so() {
    assert_eq!(cap_chars("abcdef", 3), ("abc", true));
    assert_eq!(cap_chars("abc", 3), ("abc", false));
    assert_eq!(cap_chars("äöüß", 2), ("äö", true), "a character, not a byte");
    assert_eq!(cap_chars("", 0), ("", false));
}

#[test]
fn a_table_is_checked_for_empty_twice_used_and_reserved_names() {
    assert!(check(&COMMANDS).is_empty());
    static DOUBLE: [Command; 2] = [Command::new("bold", 1), Command::new("Bold", 2)];
    assert!(check(&DOUBLE).iter().any(|p| p.contains("not lower case")));
    static TWICE: [Command; 2] = [Command::new("bold", 1), Command::new("strong", 2).aliases(&["bold"])];
    assert!(check(&TWICE).iter().any(|p| p.contains("used twice")));
    static HELP: [Command; 1] = [Command::new("help", 1)];
    assert!(check(&HELP).iter().any(|p| p.contains("used twice")), "help is the kit's");
    static RESERVED: [Command; 1] = [Command::new("x", ACTION_HELP)];
    assert!(check(&RESERVED).iter().any(|p| p.contains("reserved")));
    static EMPTY: [Command; 1] = [Command::new("", 1)];
    assert!(check(&EMPTY).iter().any(|p| p.contains("empty")));
}

#[test]
fn the_kit_adds_help_and_the_keys_page_only_when_the_app_has_one() {
    let without = Registry::new(&COMMANDS, false, 1000);
    let with = Registry::new(&COMMANDS, true, 1000);
    assert_eq!(without.count(), 9);
    assert_eq!(with.count(), 10);
    assert_eq!(without.get(8).map(|c| c.name), Some("help"));
    assert_eq!(without.get(9).map(|c| c.name), None);
    assert_eq!(with.get(9).map(|c| c.name), Some("shortcuts"));
    assert!(with.get(9).is_some_and(Command::is_builtin));
    assert!(!with.get(0).is_some_and(Command::is_builtin));
}

#[test]
fn a_name_ranks_before_a_prefix_a_keyword_and_a_title() {
    assert_eq!(listed("fill"), ["fill", "fill green"], "the exact name first, then the longer one");
    assert_eq!(listed("bo"), ["bold", "border"], "ties keep the order of the table");
    assert_eq!(listed("strong"), ["bold"], "a keyword finds the command");
    assert_eq!(listed("green"), ["fill green"], "a word of the name finds it");
    assert_eq!(listed("close"), ["exit"], "the title finds it");
    assert_eq!(listed("quit"), ["exit"], "an alias is a name");
    assert_eq!(listed("colo"), ["fill"], "a word of the title starts with it");
    assert_eq!(listed("olor"), Vec::<&str>::new(), "the middle of a word of the title is no match");
    assert_eq!(listed("zzz"), Vec::<&str>::new());
}

#[test]
fn an_argument_stays_with_a_command_that_takes_one_and_does_not_with_one_that_does_not() {
    assert_eq!(listed("goto b3"), ["goto"]);
    assert_eq!(listed("fill gr"), ["fill green"], "fill takes none: the rest is the start of another name");
    assert_eq!(listed("resize 50"), ["resize"]);
}

#[test]
fn case_and_accents_do_not_matter() {
    assert_eq!(listed("BOLD"), ["bold"]);
    assert_eq!(listed("grosse"), ["resize"], "Größe is found by grosse");
    assert_eq!(listed("andern"), ["resize"], "ändern is found by andern");
}

#[test]
fn a_bare_slash_lists_every_command_the_most_used_first() {
    let ctx = ctx();
    let used: BTreeMap<String, u32> = [("fill green".to_string(), 5), ("exit".to_string(), 2)].into_iter().collect();
    let names: Vec<&str> =
        filter(&ctx, "", &used, 100).iter().map(|hit| ctx.registry.get(hit.index).map_or("", |c| c.name)).collect();
    assert_eq!(names[..3], ["fill green", "exit", "bold"]);
    assert_eq!(names.len(), 9);
    assert!(names.contains(&"help"));
}

#[test]
fn the_choices_of_an_argument_are_listed_once_a_space_follows_the_name() {
    let ctx = ctx();
    let rows = |typed: &str| -> Vec<Option<usize>> { filter(&ctx, typed, &BTreeMap::new(), 100).iter().map(|h| h.choice).collect() };
    assert_eq!(rows("heading"), [None], "the name alone is one row");
    assert_eq!(rows("heading "), [Some(0), Some(1), Some(2)]);
    assert_eq!(rows("heading 2"), [Some(1)]);
    assert!(rows("heading 9").is_empty());
}

#[test]
fn typing_a_slash_opens_the_popup_and_removing_it_closes_it() {
    let ctx = ctx();
    let mut bar = BarState::default();
    assert!(!bar.popup_open());
    bar.set_text("/", &ctx);
    assert_eq!(bar.mode(), Mode::Command);
    assert!(bar.popup_open());
    assert_eq!(bar.hits().len(), 9, "an empty slash lists everything");
    bar.set_text("/bo", &ctx);
    assert_eq!(bar.hits().len(), 2);
    bar.set_text("", &ctx);
    assert_eq!(bar.mode(), Mode::Search, "backspace over the lone slash goes back to search");
    assert!(!bar.popup_open());
    assert!(bar.hits().is_empty());
    bar.set_text("bo", &ctx);
    assert!(!bar.popup_open(), "text without a first slash is a search");
    assert_eq!(bar.needle(), "bo");
}

#[test]
fn an_unknown_name_shows_a_line_and_enter_does_nothing() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/zzz", &ctx);
    assert!(bar.popup_open());
    assert_eq!(bar.unknown(), Some("zzz"));
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Nothing);
    bar.set_text("/bold", &ctx);
    assert_eq!(bar.unknown(), None);
}

#[test]
fn escape_closes_the_popup_then_clears_the_bar_then_gives_the_keyboard_back() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Redraw);
    assert!(!bar.popup_open(), "the popup is closed");
    assert_eq!(bar.text(), "/bo", "the text stays");
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.text(), "");
    assert_eq!(bar.mode(), Mode::Search);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur);
}

#[test]
fn escape_in_a_search_clears_it_and_the_next_one_blurs() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("budget", &ctx);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.text(), "");
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur);
}

#[test]
fn typing_after_escape_opens_the_popup_again() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    bar.press(Key::Escape, &ctx);
    bar.set_text("/bol", &ctx);
    assert!(bar.popup_open());
}

#[test]
fn enter_in_a_search_finds_the_next_match_and_shift_enter_the_previous() {
    let ctx = ctx();
    let mut bar = BarState::default();
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Nothing, "nothing is searched yet");
    bar.set_text("budget", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Step { forward: true });
    assert_eq!(bar.press(Key::ShiftEnter, &ctx), Effect::Step { forward: false });
    assert_eq!(bar.press(Key::Home, &ctx), Effect::Pass, "Home moves the caret in a search");
    assert_eq!(bar.press(Key::Tab, &ctx), Effect::Pass);
}

#[test]
fn enter_runs_the_highlighted_command_with_the_text_after_its_name() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bold", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 0, args: String::new() });
    bar.set_text("/bo", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 0, args: String::new() }, "the top row of a prefix");
    bar.set_text("/resize 50", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 7, args: "50".to_string() });
    bar.set_text("/heading 2", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 5, args: "2".to_string() }, "a choice");
}

#[test]
fn a_bare_slash_runs_nothing_until_a_row_is_chosen() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Nothing);
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Redraw);
    assert_eq!(bar.highlight(), 1);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 1, args: String::new() });
}

#[test]
fn the_arrows_move_the_highlight_and_wrap_and_home_and_end_jump() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    assert_eq!(bar.press(Key::Up, &ctx), Effect::Redraw);
    assert_eq!(bar.highlight(), 1, "up from the first row wraps to the last");
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Redraw);
    assert_eq!(bar.highlight(), 0, "down from the last row wraps to the first");
    bar.set_text("/", &ctx);
    bar.press(Key::End, &ctx);
    assert_eq!(bar.highlight(), 8);
    bar.press(Key::Home, &ctx);
    assert_eq!(bar.highlight(), 0);
    bar.press(Key::PageDown, &ctx);
    assert_eq!(bar.highlight(), PAGE_ROWS);
    bar.press(Key::PageUp, &ctx);
    assert_eq!(bar.highlight(), 0);
}

#[test]
fn the_arrows_are_the_fields_when_the_popup_is_closed() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    bar.press(Key::Escape, &ctx);
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Pass);
}

#[test]
fn the_pointer_highlights_a_row_and_enter_runs_it() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/", &ctx);
    bar.highlight_row(3);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 3, args: String::new() });
    bar.highlight_row(99);
    assert_eq!(bar.highlight(), 3, "a row that is not there is ignored");
}

#[test]
fn tab_completes_the_name_and_adds_a_space() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bo", &ctx);
    assert_eq!(bar.press(Key::Tab, &ctx), Effect::Complete("/bold ".to_string()));
    assert_eq!(bar.text(), "/bold ");
    bar.set_text("/heading ", &ctx);
    bar.press(Key::Down, &ctx);
    assert_eq!(bar.press(Key::Tab, &ctx), Effect::Complete("/heading 2".to_string()), "a choice is completed whole");
}

#[test]
fn a_required_argument_is_asked_for_before_the_command_runs() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/goto", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Complete("/goto ".to_string()));
    assert_eq!(bar.message(), Some("<cell>"));
    bar.set_text("/goto B3", &ctx);
    assert_eq!(bar.message(), None, "typing clears the message");
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Run { index: 4, args: "B3".to_string() });
}

#[test]
fn a_command_that_cannot_run_stays_listed_and_says_why() {
    let mut ctx = ctx();
    ctx.reasons = vec![Some("Select a cell".to_string())];
    let mut bar = BarState::default();
    bar.set_text("/bold", &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Redraw);
    assert_eq!(bar.message(), Some("Select a cell"));
    assert!(bar.popup_open());
    assert_eq!(bar.hits().len(), 1, "the command is still listed");
    assert_eq!(ctx.reason(0), Some("Select a cell"));
    assert_eq!(ctx.reason(1), None);
}

#[test]
fn a_run_counts_and_the_line_goes_to_the_history() {
    let ctx = ctx();
    let mut bar = BarState::default();
    let line = BarState::line_of(&COMMANDS[3], "");
    assert_eq!(line, "/fill green");
    bar.ran(&ctx, 3, &line);
    bar.ran(&ctx, 3, "/fill green");
    assert_eq!(bar.used().get("fill green"), Some(&2));
    assert_eq!(bar.history().entries(), ["/fill green"], "the same line twice in a row is kept once");
    bar.ran(&ctx, ctx.registry.count() - 1, "/help");
    assert!(!bar.used().contains_key("help"), "the kit's own commands are not counted");
    assert_eq!(BarState::line_of(&COMMANDS[4], "B3"), "/goto B3");
}

#[test]
fn up_in_an_empty_search_walks_the_lines_that_ran() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.ran(&ctx, 0, "/bold");
    bar.ran(&ctx, 7, "/resize 50");
    assert_eq!(bar.press(Key::Up, &ctx), Effect::Complete("/resize 50".to_string()));
    assert_eq!(bar.mode(), Mode::Command, "the line is a command again");
    assert_eq!(bar.press(Key::Up, &ctx), Effect::Complete("/bold".to_string()), "the walk goes on in a command line");
    assert_eq!(bar.press(Key::Up, &ctx), Effect::Nothing, "nothing is older");
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Complete("/resize 50".to_string()));
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Complete(String::new()), "past the newest: what was typed");
    assert_eq!(bar.mode(), Mode::Search);
}

#[test]
fn the_caps_cut_the_line_the_commands_and_the_rows_and_say_so_once() {
    let ctx = ctx();
    let mut bar = BarState::new(BarLimits { max_chars: 5, max_rows: 2, ..BarLimits::default() });
    let (replacement, caps) = bar.set_text("abcdefgh", &ctx);
    assert_eq!(replacement.as_deref(), Some("abcde"));
    assert_eq!(caps, [Capped::Line]);
    assert_eq!(bar.text(), "abcde");
    assert!(bar.first_report(Capped::Line));
    assert!(!bar.first_report(Capped::Line), "reported once");
    assert!(bar.report_line(Capped::Line).contains('5'));

    let (_, caps) = bar.set_text("/", &ctx);
    assert_eq!(caps, [Capped::Rows]);
    assert_eq!(bar.hits().len(), 2);

    let small = Ctx::plain(Registry::new(&COMMANDS, false, 3));
    assert!(small.registry.capped());
    assert_eq!(small.registry.count(), 4, "three commands and help");
    let mut roomy = BarState::default();
    let (_, caps) = roomy.set_text("x", &small);
    assert_eq!(caps, [Capped::Commands]);
}

#[test]
fn a_history_walks_up_and_down_and_gives_the_draft_back() {
    let mut history = History::new(3);
    history.push("one");
    history.push("two");
    history.push("two");
    history.push("");
    history.push(" secret");
    assert_eq!(history.entries(), ["one", "two"], "a repeat, a blank line and a line with a leading space are not kept");
    assert_eq!(history.up("draft"), Some("two".to_string()));
    assert_eq!(history.up("ignored"), Some("one".to_string()));
    assert_eq!(history.up("ignored"), None, "nothing is older");
    assert_eq!(history.down(), Some("two".to_string()));
    assert_eq!(history.down(), Some("draft".to_string()), "past the newest: what was typed");
    assert_eq!(history.down(), None);
    history.push("three");
    history.push("four");
    assert_eq!(history.entries(), ["two", "three", "four"], "the oldest leave first");
    assert_eq!(History::from_text(&history.to_text(), 10).entries(), history.entries());
}

#[test]
fn the_search_count_reads_current_of_total() {
    assert_eq!(SearchStatus { total: 12, current: 3 }.label(true), "3 / 12");
    assert_eq!(SearchStatus { total: 12, current: 0 }.label(true), "1 / 12");
    assert_eq!(SearchStatus { total: 0, current: 0 }.label(true), "");
    assert_eq!(SearchStatus { total: 12, current: 3 }.label(false), "", "no count without a search");
}

#[test]
fn the_window_asks_for_the_keyboard_and_gives_up_after_a_while() {
    let mut bar = BarState::default();
    assert!(!bar.focus_wanted());
    bar.want_focus();
    assert!(bar.focus_wanted());
    assert!(bar.caret_due(), "the caret goes behind the text once the field has the keyboard");
    assert!(bar.focus_tick());
    bar.focus_given();
    assert!(!bar.focus_wanted());
    bar.caret_done();
    assert!(!bar.caret_due());
    bar.want_focus();
    let mut tries = 0;
    while bar.focus_tick() {
        tries += 1;
    }
    assert_eq!(tries, usize::from(FOCUS_TICKS) - 1, "the window tries {FOCUS_TICKS} times and stops");
    assert!(!bar.focus_wanted());
}

#[test]
fn the_room_for_the_popup_is_what_the_window_measured() {
    let mut bar = BarState::default();
    assert_eq!(bar.room_px(), None);
    bar.set_room_px(f32::NAN);
    assert_eq!(bar.room_px(), None);
    bar.set_room_px(-4.0);
    assert_eq!(bar.room_px(), None, "no room at all is no measurement");
    bar.set_room_px(240.0);
    assert_eq!(bar.room_px(), Some(240.0));
}

#[test]
fn the_popup_is_as_wide_as_a_phones_window_less_its_margins_and_never_wider_than_520() {
    assert_eq!(popup_width(412.0, true), 396.0);
    assert_eq!(popup_width(200.0, true), 240.0, "never narrower than a row can be read");
    assert_eq!(popup_width(1280.0, false), 520.0);
    assert_eq!(popup_width(400.0, false), 400.0);
    assert_eq!(popup_width(f32::NAN, true), 344.0, "a window without a width is taken as 360");
}

#[test]
fn the_popup_is_as_tall_as_its_rows_and_never_taller_than_the_room() {
    assert_eq!(popup_height(3, ROW_PX_PHONE, None), 140.0);
    assert_eq!(popup_height(30, ROW_PX_PHONE, None), 9.0 * 44.0 + 8.0, "more than nine rows scroll");
    assert_eq!(popup_height(0, ROW_PX_DESKTOP, None), 36.0, "a message line is a row");
    assert_eq!(popup_height(3, ROW_PX_PHONE, Some(100.0)), 100.0, "the keyboard leaves 100");
    assert_eq!(popup_height(3, ROW_PX_PHONE, Some(10.0)), ROW_PX_PHONE, "one row at the least");
}

#[test]
fn an_effect_the_popup_leaves_for_the_main_window_is_taken_once() {
    let mut bar = BarState::default();
    assert_eq!(bar.take_deferred(), None);
    bar.defer(Effect::Run { index: 2, args: "x".to_string() });
    assert_eq!(bar.take_deferred(), Some(Effect::Run { index: 2, args: "x".to_string() }));
    assert_eq!(bar.take_deferred(), None, "once");
}

#[test]
fn a_popup_that_closed_for_a_command_comes_back_once_to_show_what_the_command_said() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/goto x", &ctx);
    bar.close_popup();
    bar.say("not a cell");
    assert!(!bar.take_reopen(), "nothing asked for it");
    bar.reopen_later();
    assert!(bar.take_reopen());
    assert!(bar.popup_open());
    assert_eq!(bar.message(), Some("not a cell"));
    assert!(!bar.take_reopen(), "once");
}

#[test]
fn a_popup_does_not_come_back_over_a_text_that_is_no_command_any_more() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/goto x", &ctx);
    bar.close_popup();
    bar.reopen_later();
    bar.set_text("budget", &ctx);
    assert!(!bar.take_reopen());
    assert!(!bar.popup_open());
}

/// The popup of a desktop is a window of its own. A key that runs a command is left for the main window, and the engine closes the popup as
/// the user's own close: the main window hears `Dismissed` and runs the command. A bar that closed the popup itself made the close its own
/// (the engine raises no `Dismissed` for that), and the command never ran.
#[test]
fn a_key_that_runs_a_command_leaves_the_popup_open_for_the_engine_to_close() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/bold", &ctx);
    assert!(bar.popup_open());
    assert_eq!(bar.list_key(Key::Enter, &ctx), PopupKey::Dismiss);
    assert!(bar.popup_open(), "the engine closes the popup, the state does it when the window has heard the close");
    assert_eq!(bar.take_deferred(), Some(Effect::Run { index: 0, args: String::new() }));
    bar.close_popup();
    assert!(!bar.popup_open());
}

#[test]
fn a_key_that_moves_the_highlight_redraws_and_leaves_nothing_for_the_main_window() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/b", &ctx);
    assert_eq!(bar.list_key(Key::Down, &ctx), PopupKey::Redraw);
    assert_eq!(bar.take_deferred(), None);
    assert!(bar.popup_open());
}

#[test]
fn a_command_that_needs_an_argument_leaves_its_name_for_the_field() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("/goto", &ctx);
    assert_eq!(bar.list_key(Key::Enter, &ctx), PopupKey::Dismiss);
    assert_eq!(bar.take_deferred(), Some(Effect::Complete("/goto ".to_string())), "the field is in the main window");
}

/// The popup is a console that drops down from the bar. Half the window is the most it covers, whatever room the bar has below it.
#[test]
fn the_popup_covers_at_most_half_the_window() {
    assert_eq!(POPUP_MAX_SHARE, 0.5);
    // a desktop window of 760 px with the bar at the top: 700 px are free below it, the popup takes 380
    assert_eq!(popup_room(760.0, 700.0), 380.0);
    // a phone of 915 px: the popup takes 457 at the most
    assert_eq!(popup_room(915.0, 800.0), 457.5);
    // a room that is smaller than half stays what it is
    assert_eq!(popup_room(915.0, 120.0), 120.0);
}

#[test]
fn the_keyboard_counts_through_the_room_below_the_bar_and_the_half_still_holds() {
    // 915 px with a keyboard of 336 px: the bar at 150 px leaves 915 - 336 - 150 = 429 px above the keyboard, less the edge
    assert_eq!(popup_room(915.0, 429.0 - 8.0), 421.0, "the keyboard's room is the smaller");
    // the bar at the top and the keyboard down: the half is the smaller
    assert_eq!(popup_room(915.0, 915.0 - 150.0 - 8.0), 457.5);
}

#[test]
fn a_window_with_no_room_below_the_bar_still_shows_a_row() {
    assert_eq!(popup_room(915.0, -30.0), ROW_PX_PHONE);
    assert_eq!(popup_room(915.0, 0.0), ROW_PX_PHONE);
    assert_eq!(popup_room(60.0, 500.0), ROW_PX_PHONE, "half of 60 is less than a row");
    let mut bar = BarState::default();
    bar.set_room_px(popup_room(915.0, -30.0));
    assert_eq!(bar.room_px(), Some(ROW_PX_PHONE), "the room is stated and the popup is not left without a limit");
}

#[test]
fn a_window_height_that_is_no_number_leaves_the_room_as_measured() {
    assert_eq!(popup_room(f32::NAN, 300.0), 300.0);
    assert_eq!(popup_room(0.0, 300.0), 300.0);
    assert_eq!(popup_room(f32::INFINITY, 300.0), 300.0);
    assert_eq!(popup_room(915.0, f32::NAN), 457.5, "a room that is no number leaves the half as the limit");
}

/// Nine rows of a phone are 404 px: the cap of half the window gives the list a scroll in a window of 700 px or less.
#[test]
fn the_nine_rows_of_a_short_window_scroll_inside_the_cap() {
    let room = popup_room(600.0, 600.0 - 100.0);
    assert_eq!(room, 300.0);
    assert_eq!(popup_height(30, ROW_PX_PHONE, Some(room)), 300.0, "the list scrolls in 300 px");
    assert_eq!(popup_height(30, ROW_PX_DESKTOP, Some(room)), 9.0 * 28.0 + 8.0, "a desktop's nine rows are 260 and fit");
    assert_eq!(popup_height(3, ROW_PX_DESKTOP, Some(room)), 3.0 * 28.0 + 8.0, "few rows keep their own height");
}

/// A bar with the word `word` typed and an app that lists `listed` rows of `total` for it in a popover.
fn bar_with_results(word: &str, listed: usize, total: usize) -> (BarState, Ctx<'static>) {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text(word, &ctx);
    bar.set_results(listed, total, true);
    (bar, ctx)
}

#[test]
fn a_word_typed_in_the_bar_shows_the_results_popover_when_the_app_offers_one() {
    let ctx = ctx();
    let mut bar = BarState::default();
    bar.set_text("notes", &ctx);
    assert!(!bar.results_open(), "an app that lists no results has no popover, and Enter steps as it did");
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::Step { forward: true });
    bar.set_results(3, 3, true);
    assert!(bar.results_open());
    assert!(!bar.popup_open(), "the popover is no command popup");
    bar.set_text("", &ctx);
    assert!(!bar.results_open(), "an empty bar has no results");
    bar.set_text("/bold", &ctx);
    assert!(!bar.results_open(), "a command line has none either");
    bar.set_text("notes", &ctx);
    bar.set_results(3, 3, false);
    assert!(!bar.results_open(), "an app whose own view shows the results offers no popover");
}

#[test]
fn the_arrows_move_in_the_results_and_wrap_with_the_show_all_row_last() {
    let (mut bar, ctx) = bar_with_results("notes", 3, 12);
    assert_eq!(bar.result_rows(), 4, "three rows and the row that shows all twelve");
    assert_eq!(bar.result_row(), 0);
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Redraw);
    assert_eq!(bar.result_row(), 1);
    assert_eq!(bar.press(Key::End, &ctx), Effect::Redraw);
    assert_eq!(bar.result_row(), 3, "the last row is Show all");
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Redraw);
    assert_eq!(bar.result_row(), 0, "down from the last wraps to the first");
    assert_eq!(bar.press(Key::Up, &ctx), Effect::Redraw);
    assert_eq!(bar.result_row(), 3, "up from the first wraps to the last");
    assert_eq!(bar.press(Key::PageUp, &ctx), Effect::Redraw);
    assert_eq!(bar.result_row(), 0);
}

#[test]
fn the_show_all_row_is_there_whenever_something_was_found() {
    let (bar, _ctx) = bar_with_results("notes", 3, 3);
    assert_eq!(bar.result_rows(), 4, "the view with the columns and the filters is one row away, also for three results");
    let (bar, _ctx) = bar_with_results("notes", 0, 0);
    assert_eq!(bar.result_rows(), 0, "nothing found: no row, Enter opens the view anyway");
}

#[test]
fn enter_goes_to_the_highlighted_result_and_the_last_row_shows_all() {
    let (mut bar, ctx) = bar_with_results("notes", 3, 12);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::OpenResult { row: 0 });
    bar.press(Key::Down, &ctx);
    bar.press(Key::Down, &ctx);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::OpenResult { row: 2 });
    bar.press(Key::Down, &ctx);
    assert_eq!(bar.result_row(), 3);
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::ShowAll, "the row after the results shows them all");
    assert_eq!(bar.press(Key::ShiftEnter, &ctx), Effect::ShowAll, "Shift and Enter show all from any row");
}

#[test]
fn a_search_that_found_nothing_opens_the_own_view_on_enter() {
    let (mut bar, ctx) = bar_with_results("zzz", 0, 0);
    assert_eq!(bar.result_rows(), 0);
    assert_eq!(bar.press(Key::Down, &ctx), Effect::Pass, "no rows, no arrows");
    assert_eq!(bar.press(Key::Enter, &ctx), Effect::ShowAll, "the view says what to try instead");
}

#[test]
fn escape_puts_the_results_away_with_the_text_and_the_next_escape_gives_the_keyboard_back() {
    let (mut bar, ctx) = bar_with_results("notes", 3, 3);
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Clear);
    assert_eq!(bar.text(), "");
    assert_eq!(bar.press(Key::Escape, &ctx), Effect::Blur, "two presses leave the bar, as a console does");
}

#[test]
fn a_press_outside_hides_the_results_until_the_text_changes() {
    let (mut bar, ctx) = bar_with_results("notes", 3, 3);
    bar.close_popup();
    assert!(!bar.results_open());
    assert!(bar.text() == "notes", "the text stays");
    bar.set_text("notes.", &ctx);
    assert!(bar.results_open(), "a new letter shows them again");
}

#[test]
fn the_highlight_goes_back_to_the_first_result_with_every_letter_and_stays_inside_the_rows() {
    let (mut bar, ctx) = bar_with_results("not", 5, 5);
    bar.press(Key::End, &ctx);
    assert_eq!(bar.result_row(), 5, "the last row is Show all");
    bar.set_text("note", &ctx);
    assert_eq!(bar.result_row(), 0);
    bar.highlight_result(3);
    assert_eq!(bar.result_row(), 3);
    bar.set_results(2, 2, true);
    assert_eq!(bar.result_row(), 2, "fewer rows than the highlight: it moves to the last (Show all)");
    bar.highlight_result(9);
    assert_eq!(bar.result_row(), 2, "a row that is not listed is not highlighted");
}
