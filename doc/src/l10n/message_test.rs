use super::*;
use fluent_syntax::{ast::Entry, parser};

fn parts_of(source: &str) -> Result<Vec<Part>, String> {
    let resource = parser::parse(source).map_err(|(_, e)| format!("{e:?}"))?;
    let mut terms = Terms::new();
    terms.insert("azul".to_string(), "Azul".to_string());
    let mut used = BTreeSet::new();
    for entry in &resource.body {
        if let Entry::Message(message) = entry {
            let pattern = message.value.as_ref().ok_or("no value")?;
            return parse_pattern(pattern, &terms, &mut used);
        }
    }
    Err("no message".to_string())
}

fn text(s: &str) -> Part {
    Part::Text(s.to_string())
}

#[test]
fn a_text_is_one_part() {
    assert_eq!(parts_of("a = Hello there\n").unwrap(), vec![text("Hello there")]);
}

#[test]
fn a_variable_splits_the_text() {
    assert_eq!(
        parts_of("a = Hello { $name }!\n").unwrap(),
        vec![text("Hello "), Part::Var("name".to_string()), text("!")]
    );
}

#[test]
fn a_term_is_written_out_and_joins_the_text() {
    assert_eq!(parts_of("a = Use { -azul } now\n").unwrap(), vec![text("Use Azul now")]);
    let error = parts_of("a = Use { -nothing } now\n").unwrap_err();
    assert!(error.contains("-nothing"), "{error}");
}

#[test]
fn markup_makes_elements_with_children() {
    let parts = parts_of("a = See <a n=\"docs\">the <em>docs</em></a> and <code>x</code><br>done\n").unwrap();
    assert_eq!(
        parts,
        vec![
            text("See "),
            Part::Elem {
                tag: Tag::A,
                name: Some("docs".to_string()),
                children: vec![
                    text("the "),
                    Part::Elem {
                        tag: Tag::Em,
                        name: None,
                        children: vec![text("docs")]
                    }
                ]
            },
            text(" and "),
            Part::Elem {
                tag: Tag::Code,
                name: None,
                children: vec![text("x")]
            },
            Part::Br,
            text("done"),
        ]
    );
}

#[test]
fn a_select_has_its_variants_and_one_default() {
    let parts = parts_of("a =\n    { $n ->\n        [one] { $n } file\n       *[other] { $n } files\n    }\n").unwrap();
    assert_eq!(parts.len(), 1);
    match &parts[0] {
        Part::Select { var, cases, default } => {
            assert_eq!(var, "n");
            assert_eq!(default, "other");
            assert_eq!(cases.len(), 2);
            assert_eq!(cases[0].0, "one");
            assert_eq!(cases[0].1, vec![Part::Var("n".to_string()), text(" file")]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_less_than_sign_that_a_string_literal_writes_is_text() {
    let parts = parts_of("a = fake:{ \"<\" }file> reads a file\n").expect("the literal is the choice of the translator");
    assert_eq!(parts, vec![Part::Text("fake:<file> reads a file".to_string())]);
    assert!(parts_of("a = fake:<file> reads a file\n").unwrap_err().contains("tag"));
}

#[test]
fn what_the_site_does_not_use_is_refused() {
    for (source, word) in [
        ("a = { NUMBER($n) }\n", "function"),
        ("a = { other }\n", "reference"),
        ("a = { 5 }\n", "number"),
        ("a = <b>bold</b>\n", "tag"),
        ("a = <a n=\"x\">open\n", "not closed"),
        ("a = </em>\n", "no opening"),
        ("a = <em>x</code>\n", "closed by"),
        ("a = <a n=\"x\">a <a n=\"y\">b</a></a>\n", "inside an <a>"),
        ("a =\n    { \"x\" ->\n       *[other] y\n    }\n", "variable"),
        (
            "a =\n    { $n ->\n       *[other] { $m ->\n          *[other] y\n        }\n    }\n",
            "inside a select",
        ),
    ] {
        let error = parts_of(source).unwrap_err();
        assert!(error.contains(word), "{source:?} gave {error:?}, wanted a word `{word}`");
    }
}

#[test]
fn a_string_literal_writes_a_brace() {
    assert_eq!(parts_of("a = Use { \"{\" } here\n").unwrap(), vec![text("Use { here")]);
}

#[test]
fn variables_and_markup_are_listed() {
    let parts = parts_of("a = <a n=\"x\">{ $n } things</a> and <a n=\"x\">{ $m }</a><br>\n").unwrap();
    let vars: Vec<String> = variables(&parts).into_iter().collect();
    assert_eq!(vars, vec!["m".to_string(), "n".to_string()]);
    let (outside, inside) = markup(&parts);
    assert_eq!(outside.get("a:x"), Some(&2));
    assert_eq!(outside.get("br"), Some(&1));
    assert!(inside.is_empty());
    assert_eq!(plain_text(&parts), "{n} things and {m} ");
}
