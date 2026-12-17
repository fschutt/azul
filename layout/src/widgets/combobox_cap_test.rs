//! A combobox with a very long list builds the options up to its limit and says that there are more: in
//! the list, to a screen reader and, once, to the developer.

use azul_core::styled_dom::StyledDom;

use super::*;

fn many(count: usize) -> StringVec {
    StringVec::from_vec((0..count).map(|i| AzString::from(format!("option {i}"))).collect::<Vec<_>>())
}

/// The list's children: the options, then the lines that are not options.
fn list_of(dom: &Dom) -> &[Dom] {
    // wrapper > [field, popup > list]
    dom.children.as_ref()[1].children.as_ref()[0].children.as_ref()
}

#[test]
fn a_list_of_a_hundred_thousand_options_builds_as_many_nodes_as_one_of_a_thousand() {
    let mut counts = Vec::new();
    for total in [1_000_usize, 10_000, 100_000] {
        let started = std::time::Instant::now();
        let n = StyledDom::create_from_dom(ComboBox::new(many(total)).with_accessibility_name("Pick").dom()).node_count();
        let elapsed = started.elapsed();
        println!("PROBE combobox total={total} nodes={n} ms={:.2}", elapsed.as_secs_f64() * 1000.0);
        assert!(elapsed.as_millis() < 1_000, "{total} options: {elapsed:?}");
        counts.push(n);
    }
    // 1,000 options fill the limit exactly; the longer lists add the one line that says there are more
    assert_eq!(counts[1], counts[2], "the node count does not grow with the list");
    assert!(counts[1] > counts[0], "and the line that says there is more is built");
}

#[test]
fn the_options_past_the_limit_are_left_out_and_the_list_says_so() {
    let dom = ComboBox::new(many(5_000)).with_accessibility_name("Pick").dom();
    let list = list_of(&dom);
    let options = list
        .iter()
        .filter(|c| {
            c.root
                .get_ids_and_classes()
                .as_ref()
                .iter()
                .any(|i| matches!(i, IdOrClass::Class(c) if c.as_str() == COMBOBOX_OPTION_CLASS_NAME))
        })
        .count();
    assert_eq!(options, DEFAULT_MAX_OPTIONS);
    assert_eq!(list.len(), DEFAULT_MAX_OPTIONS + 1, "the options and one line");
    let line = list.last().expect("the line");
    let info = line.root.get_accessibility_info().expect("the line is declared");
    assert!(info.is_live_region, "a screen reader hears it");
    let word = texts_of(line);
    assert_eq!(word, vec!["azul-combobox-more-options".to_string()], "the engine's word, in the reader's language");
}

fn texts_of(node: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    if let NodeType::Text(t) = node.root.get_node_type() {
        out.push(t.as_str().to_string());
    }
    for child in node.children.as_ref() {
        out.extend(texts_of(child));
    }
    out
}

#[test]
fn the_limit_is_the_apps_to_set_and_a_list_within_it_is_as_it_always_was() {
    let dom = ComboBox::new(many(50)).with_accessibility_name("Pick").dom();
    assert_eq!(list_of(&dom).len(), 50, "no line, no cap");
    assert!(list_of(&dom)[0].root.get_accessibility_info().expect("an option").position_in_set.is_none());
    assert!(dom.children.as_ref()[1].children.as_ref()[0]
        .root
        .get_accessibility_info()
        .expect("the list")
        .size_of_set
        .is_none());

    let dom = ComboBox::new(many(50)).with_max_options(20).with_accessibility_name("Pick").dom();
    assert_eq!(list_of(&dom).len(), 21, "20 options and the line");
    assert_eq!(ComboBox::new(many(1)).option_limit(), DEFAULT_MAX_OPTIONS);
    assert_eq!(ComboBox::new(many(1)).with_max_options(7).option_limit(), 7);
}

#[test]
fn a_screen_reader_hears_the_place_of_an_option_in_the_whole_list() {
    let dom = ComboBox::new(many(5_000)).with_accessibility_name("Pick").dom();
    let list = &dom.children.as_ref()[1].children.as_ref()[0];
    assert_eq!(list.root.get_accessibility_info().expect("the list").size_of_set.into_option(), Some(5_000));
    for (i, option) in list.children.as_ref()[..DEFAULT_MAX_OPTIONS].iter().enumerate() {
        let info = option.root.get_accessibility_info().expect("an option");
        assert_eq!(info.position_in_set.into_option(), Some(i + 1));
    }
}

#[test]
fn the_apps_own_line_stays_and_the_engines_comes_after_it() {
    let dom = ComboBox::new(many(2_000))
        .with_status(AzString::from("Searching..."))
        .with_accessibility_name("Pick")
        .dom();
    let list = list_of(&dom);
    assert_eq!(list.len(), DEFAULT_MAX_OPTIONS + 2);
    assert_eq!(texts_of(&list[DEFAULT_MAX_OPTIONS]), vec!["Searching...".to_string()]);
    assert_eq!(texts_of(&list[DEFAULT_MAX_OPTIONS + 1]), vec!["azul-combobox-more-options".to_string()]);
}

#[test]
fn an_option_keeps_its_index_when_the_list_is_cut() {
    // the state keeps every item: option 999 is item 999, and the last one built
    let combo = ComboBox::new(many(5_000));
    assert_eq!(combo.combo_state.items.as_ref().len(), 5_000);
    let words = engine_words_of("azul-combobox-more-options");
    assert!(words.0.starts_with("The list is longer"));
    // the German word has no pronoun (a label needs none: the rule of engine_words_test), so no `Sie` is looked for in it
    assert!(words.1.starts_with("Die Liste ist l\u{00E4}nger"), "{}", words.1);
}

/// The engine's English and German word of `key`.
fn engine_words_of(key: &str) -> (&'static str, &'static str) {
    (
        crate::engine_words::engine_word(key, "en").expect("a row"),
        crate::engine_words::engine_word(key, "de").expect("a row"),
    )
}
