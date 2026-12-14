use super::*;

fn open(ev: &Ev) -> (&str, &[Attr], bool) {
    match ev {
        Ev::Open { name, attrs, void, .. } => (name.as_str(), attrs.as_slice(), *void),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_page_is_cut_into_tags_text_and_raw_bodies() {
    let src = "<!DOCTYPE html><html lang=\"en\"><head><title>Hi</title><script>if (a < b) {}</script></head><body><!-- c --><p class=x>One<br>two</p></body></html>";
    let events = scan(src);
    let names: Vec<String> = events
        .iter()
        .map(|e| match e {
            Ev::Open { name, .. } => format!("<{name}>"),
            Ev::Close { name, .. } => format!("</{name}>"),
            Ev::Text { start, end } => format!("'{}'", &src[*start..*end]),
            Ev::Raw { name, start, end } => format!("raw {name} '{}'", &src[*start..*end]),
            Ev::Skip { .. } => "skip".to_string(),
        })
        .collect();
    assert_eq!(
        names.join(" "),
        "skip <html> <head> <title> 'Hi' </title> <script> raw script 'if (a < b) {}' </script> </head> <body> skip <p> 'One' <br> 'two' </p> </body> </html>"
    );
}

#[test]
fn attributes_have_their_values_and_ranges() {
    let src = "<a href=\"/x\" data-n='y' hidden class=z aria-label=\"A > B\">t</a>";
    let events = scan(src);
    let (name, attrs, void) = open(&events[0]);
    assert_eq!((name, void), ("a", false));
    let pairs: Vec<(String, Option<String>)> = attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
    assert_eq!(
        pairs,
        vec![
            ("href".to_string(), Some("/x".to_string())),
            ("data-n".to_string(), Some("y".to_string())),
            ("hidden".to_string(), None),
            ("class".to_string(), Some("z".to_string())),
            ("aria-label".to_string(), Some("A > B".to_string())),
        ]
    );
    for a in attrs.iter().filter(|a| a.value.is_some()) {
        assert_eq!(&src[a.vstart..a.vend], a.value.as_deref().unwrap());
    }
    // one more attribute goes before the `>` of the tag
    if let Ev::Open { ins, end, .. } = &events[0] {
        assert_eq!(&src[*ins..*end], ">");
    }
}

#[test]
fn a_void_tag_and_a_self_closing_tag_have_no_closing_tag() {
    let events = scan("<img src=\"a\"><svg><path d=\"M0 0\"/></svg><br/>");
    let voids: Vec<(String, bool)> = events
        .iter()
        .filter_map(|e| match e {
            Ev::Open { name, void, .. } => Some((name.clone(), *void)),
            _ => None,
        })
        .collect();
    assert_eq!(
        voids,
        vec![
            ("img".to_string(), true),
            ("svg".to_string(), false),
            ("path".to_string(), true),
            ("br".to_string(), true),
        ]
    );
    let src = "<path d=\"x\"/>";
    if let Ev::Open { ins, end, .. } = &scan(src)[0] {
        assert_eq!(&src[*ins..*end], "/>");
    }
}

#[test]
fn a_less_than_sign_in_text_is_text() {
    let events = scan("<p>1 < 2 and a <b>c</b></p>");
    let texts: Vec<&Ev> = events.iter().filter(|e| matches!(e, Ev::Text { .. })).collect();
    assert_eq!(texts.len(), 2, "{events:?}");
    assert_eq!(texts[0], &Ev::Text { start: 3, end: 15 }, "the sign stays in the text before it");
}

#[test]
fn the_pieces_cover_a_page_with_no_gap_in_the_text() {
    let src = "<ul>\n<li>é<a href=\"/ü\">ß</a></li>\n</ul>\n";
    let mut at = 0;
    for ev in scan(src) {
        let (start, end) = match &ev {
            Ev::Open { start, end, .. } | Ev::Close { start, end, .. } | Ev::Text { start, end } | Ev::Skip { start, end } => (*start, *end),
            Ev::Raw { start, end, .. } => (*start, *end),
        };
        assert_eq!(start, at, "{ev:?}");
        at = end;
    }
    assert_eq!(at, src.len());
}
