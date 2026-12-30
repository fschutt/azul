//! Files of translations made to end the program or to fill its memory.

use super::*;

fn over(source: &str) -> Over {
    match size_of(source) {
        Size::Over(over) => over,
        Size::Parts(parts) => panic!("{parts} parts were let through"),
    }
}

fn parts(source: &str) -> usize {
    match size_of(source) {
        Size::Parts(parts) => parts,
        Size::Over(over) => panic!("refused: {over}"),
    }
}

/// Each of these is nested ten thousand deep for the parser.
#[test]
fn ten_thousand_braces_inside_each_other_are_refused() {
    let deep = 10_000;
    let hostile = [
        format!("k = {}", "{".repeat(deep)),
        format!("k = {}", "{ ".repeat(deep)),
        format!("k = {}", "{\n".repeat(deep)),
        format!("k = {}", "{ A(".repeat(deep)),
        // The name of a call at the beginning of a line begins no message.
        format!("k = {}", "{\nA(".repeat(deep)),
        format!("k = {{ {}", "A(".repeat(deep)),
        format!("k =\n    .a = {}", "{".repeat(deep)),
        // A quote in a text opens no string that hides the braces.
        format!("k = \" {}", "{".repeat(deep)),
        format!("k = {{ $n ->\n   *[a] \" {}", "{".repeat(deep)),
        // A string is over at its quote and at the end of its line.
        format!("k = {{ \"\\\"\" {}", "{".repeat(deep)),
        format!("k = {{ \"\nl = {}", "{".repeat(deep)),
        // Brackets in a text close no call.
        format!("k = {}", "{ A({ $n ->\n   *[a] ) ) ) ".repeat(deep)),
        format!("-t = {}", "{ $n ->\n *[a] ".repeat(deep)),
    ];
    for source in &hostile {
        let shown: String = source.chars().take(30).collect();
        assert_eq!(over(source), Over::Depth, "{shown:?}");
    }
}

#[test]
fn a_file_of_short_messages_is_refused_before_it_fills_the_memory() {
    assert_eq!(over(&"a=b\n".repeat(1 << 20)), Over::Parts);
    let placeables = format!("k = {}", "{$a}".repeat(1 << 20));
    assert_eq!(over(&placeables), Over::Parts);
}

#[test]
fn a_call_with_too_many_names_is_refused() {
    let names: String = (0..1_000).map(|i| format!("a{i}:1 ")).collect();
    assert_eq!(over(&format!("k = {{ NUMBER($n, {names}) }}")), Over::Names);
}

/// What translations have: braces as text, smileys, selections inside selections, comments.
#[test]
fn translations_as_people_write_them_are_let_through() {
    let mut file = String::new();
    for i in 0..200 {
        file.push_str(&format!(
            "# a comment with {{{{{{ and (\n\
             brace-{i} = {{\"{{\"}} opens, {{ \"}}\" }} closes\n\
             smile-{i} = saved :( and (again\n\
             -term-{i} = Azul\n\
             count-{i} = {{ $n ->\n\
             \u{20}   [one] {{ NUMBER($n, minimumFractionDigits: 2) }} file :)\n\
             \u{20}  *[other] {{ $m ->\n\
             \u{20}       [one] a \"quoted {{ -term-{i} }}\"\n\
             \u{20}      *[other] {{ $n }} files\n\
             \u{20}   }}\n\
             }}\n\
             \u{20}   .title = {{ $n }}\n"
        ));
    }
    assert!(parts(&file) < 10_000);
    assert!(fluent_syntax::parser::parse(file.as_str()).is_ok());
}

/// The parser comes back from the deepest file that is let through, on the stack of a thread.
#[test]
fn the_deepest_file_that_is_let_through_is_parsed() {
    let source = format!(
        "k = {}\"a\"{}\n",
        "{ ".repeat(MAX_DEPTH),
        " }".repeat(MAX_DEPTH)
    );
    assert_eq!(parts(&source), 2 + MAX_DEPTH);
    assert!(fluent_syntax::parser::parse(source.as_str()).is_ok());
}

/// A pack: the hostile file is left out with a reason, the good one is there.
#[test]
fn a_hostile_file_in_a_pack_is_left_out() {
    let file = |path: &str, text: String| (path.to_string(), text);
    let zip = super::super::create_fluent_zip_from_strings(vec![
        file("de-DE.fluent", format!("k = {}", "{".repeat(100_000))),
        file("en-US.fluent", "k = v\n".to_string()),
    ])
    .expect("a pack");
    let localizer = super::super::FluentLocalizerHandle::create("en-US", &[]);
    let loaded = localizer.load_from_zip(&zip);
    assert_eq!((loaded.files_loaded, loaded.files_failed), (1, 1));
    assert!(localizer.has_message("en-US", "k"));
    assert!(!localizer.add_resource("en-US", &"{".repeat(100_000)));
    assert!(matches!(
        super::super::check_fluent_syntax(&format!("k = {}", "{".repeat(100_000))),
        super::super::FluentSyntaxCheckResult::Errors(_)
    ));
}

/// Files that are each let through come to the limit of the pack.
#[test]
fn the_parts_of_a_pack_count_together() {
    let files = (0..4)
        .map(|i| {
            let messages: String = (0..60_000).map(|k| format!("k{i}-{k}=b\n")).collect();
            (format!("en-US/{i}.fluent"), messages)
        })
        .collect();
    let zip = super::super::create_fluent_zip_from_strings(files).expect("a pack");
    let localizer = super::super::FluentLocalizerHandle::create("en-US", &[]);
    let loaded = localizer.load_from_zip(&zip);
    assert_eq!((loaded.files_loaded, loaded.files_failed), (3, 1));
}
