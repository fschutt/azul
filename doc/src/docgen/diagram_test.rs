use super::*;

fn bx(label: &str, note: Option<&str>, via: Option<&str>) -> DiagramBox {
    DiagramBox {
        label: label.to_string(),
        note: note.map(str::to_string),
        via: via.map(str::to_string),
    }
}

fn chain(title: Option<&str>, boxes: Vec<DiagramBox>) -> Column {
    Column { title: title.map(str::to_string), boxes }
}

fn diagram(columns: Vec<Column>) -> Diagram {
    Diagram { alt: "A chain of boxes.".to_string(), columns }
}

fn one() -> Diagram {
    diagram(vec![chain(
        None,
        vec![
            bx("First", Some("the start"), None),
            bx("Second", Some("in the middle"), Some("then")),
            bx("Third", None, Some("at last")),
        ],
    )])
}

fn two() -> Diagram {
    diagram(vec![
        chain(Some("Left"), vec![bx("A", Some("one"), None), bx("B", Some("two"), None)]),
        chain(Some("Right"), vec![bx("Small proxy on your VM", Some("caches, compresses, serves"), None), bx("D", None, None)]),
    ])
}

/// The numbers of an attribute on every element `<tag ...>` of the picture, in order.
fn numbers(svg: &str, tag: &str, attribute: &str) -> Vec<i32> {
    svg.split(&format!("<{tag} "))
        .skip(1)
        .map(|element| {
            let element = &element[..element.find('>').unwrap()];
            let at = element.find(&format!(" {attribute}=\"")).unwrap_or_else(|| panic!("{attribute} in {element}"));
            let from = at + attribute.len() + 3;
            element[from..][..element[from..].find('"').unwrap()].parse().unwrap()
        })
        .collect()
}

#[test]
fn a_text_is_wrapped_at_words_and_a_word_that_is_too_long_stands_alone() {
    assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap("one two three", 20), ["one two three"]);
    assert_eq!(wrap("  spaced   out  ", 20), ["spaced out"]);
    assert_eq!(wrap("a verylongword b", 4), ["a", "verylongword", "b"]);
    assert!(wrap("", 5).is_empty());
}

#[test]
fn a_diagram_is_one_svg_with_its_alt_text_a_rect_for_each_box_and_an_arrow_between_boxes() {
    let svg = svg_html(&one());
    assert!(svg.starts_with("<svg class=\"dg-svg\""), "{svg}");
    assert!(svg.contains("role=\"img\" aria-label=\"A chain of boxes.\""), "{svg}");
    assert!(svg.contains("<title>A chain of boxes.</title>"), "{svg}");
    assert_eq!(svg.matches("<rect ").count(), 3, "{svg}");
    assert_eq!(svg.matches("<path class=\"dg-arrow\"").count(), 2, "an arrow between two boxes");
    assert_eq!(svg.matches("class=\"dg-via\"").count(), 2, "{svg}");
    assert!(svg.contains(">then</text>") && svg.contains(">at last</text>"), "{svg}");
    assert!(svg.ends_with("</svg>"));
    assert_eq!(svg.matches("<svg").count(), 1);
}

#[test]
fn the_picture_is_360_wide_and_every_box_stands_inside_it_and_in_order() {
    for d in [one(), two()] {
        let svg = svg_html(&d);
        let height: i32 = {
            let at = svg.find("viewBox=\"0 0 360 ").unwrap() + "viewBox=\"0 0 360 ".len();
            svg[at..][..svg[at..].find('"').unwrap()].parse().unwrap()
        };
        assert!(svg.contains(&format!("width=\"{WIDTH}\" height=\"{height}\"")), "{svg}");
        let (xs, ys) = (numbers(&svg, "rect", "x"), numbers(&svg, "rect", "y"));
        let (ws, hs) = (numbers(&svg, "rect", "width"), numbers(&svg, "rect", "height"));
        for i in 0..xs.len() {
            assert!(xs[i] >= 10 && xs[i] + ws[i] <= WIDTH - 10, "box {i} inside the picture");
            assert!(ys[i] + hs[i] <= height - 10, "box {i} above the bottom edge");
        }
        let lowest = (0..xs.len()).map(|i| ys[i] + hs[i]).max().unwrap();
        assert_eq!(height, lowest + 10, "the picture ends just under the lowest box");
    }
}

#[test]
fn every_line_of_text_fits_the_box_it_stands_in() {
    // the width of a line is at most its characters at 0.6 of the font size
    let d = two();
    let svg = svg_html(&d);
    let width = column_width(2);
    for (class, font) in [("dg-label", LABEL_FONT), ("dg-note", NOTE_FONT)] {
        for line in svg.lines().filter(|l| l.contains(&format!("class=\"{class}\""))) {
            let text = &line[line.find('>').unwrap() + 1..line.rfind("</text>").unwrap()];
            let wide = text.chars().count() as i32 * font * 6 / 10;
            assert!(wide <= width - 2 * BOX_PAD_X, "`{text}` is {wide} units wide in a box of {width}");
        }
    }
    assert!(svg.contains(">Small proxy on</text>") && svg.contains(">your VM</text>"), "{svg}");
}

#[test]
fn the_text_is_at_least_13_units_and_the_colors_come_from_the_theme() {
    assert!(LABEL_FONT >= 13 && NOTE_FONT >= 13 && TITLE_FONT >= 13, "no tiny text");
    let css = include_str!("../../templates/flora.css");
    let rule = |name: &str| {
        let at = css.find(&format!("\n{name} {{")).or_else(|| css.find(&format!(".{name} {{"))).unwrap_or_else(|| panic!("{name}"));
        css[at..][..css[at..].find('}').unwrap()].to_string()
    };
    assert!(rule(".dg-box").contains("fill: var(--fl-sur)") && rule(".dg-box").contains("var(--tab-line"), "{}", rule(".dg-box"));
    assert!(rule(".dg-arrow").contains("var(--tab-line"), "the arrow has the color of the product");
    assert!(rule(".dg-label").contains("font-size: 15px"));
    let note = css.lines().find(|l| l.starts_with(".dg-note, .dg-via")).unwrap();
    assert!(note.contains("font-size: 13px"), "{note}");
    assert!(css.contains(".dg-svg { display: block; width: 100%;"), "the picture takes the width of its column");
}

#[test]
fn two_columns_stand_side_by_side_with_their_titles_above_them() {
    let svg = svg_html(&two());
    let xs = numbers(&svg, "rect", "x");
    assert_eq!(xs, [10, 10, 187, 187], "{svg}");
    assert_eq!(svg.matches("class=\"dg-title\"").count(), 2, "{svg}");
    assert!(svg.contains(">Left</text>") && svg.contains(">Right</text>"));
    let ys = numbers(&svg, "rect", "y");
    assert_eq!(ys[0], ys[2], "the columns start at the same height");
    assert!(ys[0] >= 10 + TITLE_HEIGHT, "the boxes stand under the titles");
}

#[test]
fn an_arrow_may_carry_a_word_only_in_a_diagram_of_one_column() {
    assert!(validate(&one()).is_empty(), "{:?}", validate(&one()));
    let mut d = two();
    d.columns[0].boxes[1].via = Some("then".to_string());
    assert!(validate(&d).iter().any(|p| p.contains("one column")), "{:?}", validate(&d));
    let mut d = one();
    d.columns[0].boxes[0].via = Some("before the first".to_string());
    assert!(validate(&d).iter().any(|p| p.contains("first box")), "{:?}", validate(&d));
}

#[test]
fn validate_names_what_is_wrong_with_a_diagram() {
    let mut d = one();
    d.alt = " ".to_string();
    assert!(validate(&d).iter().any(|p| p.contains("alt text")));
    let mut d = one();
    d.alt = vec!["word"; ALT_WORDS_MAX + 1].join(" ");
    assert!(validate(&d).iter().any(|p| p.contains("alt text")));
    assert!(validate(&diagram(Vec::new())).iter().any(|p| p.contains("one or two columns")));
    let three = diagram(vec![chain(None, vec![bx("a", None, None), bx("b", None, None)]); 3]);
    assert!(validate(&three).iter().any(|p| p.contains("one or two columns")));
    let lonely = diagram(vec![chain(None, vec![bx("a", None, None)])]);
    assert!(validate(&lonely).iter().any(|p| p.contains("two to")));
    let long = diagram(vec![chain(None, vec![bx(&"x".repeat(LABEL_CHARS_MAX + 1), None, None), bx("b", None, None)])]);
    assert!(validate(&long).iter().any(|p| p.contains("label")));
    // a word wider than a box of two columns
    let wide = diagram(vec![
        chain(None, vec![bx("a", None, None), bx("b", None, None)]),
        chain(None, vec![bx("Supercalifragilistic", None, None), bx("b", None, None)]),
    ]);
    assert!(validate(&wide).iter().any(|p| p.contains("wider than its box")), "{:?}", validate(&wide));
}

#[test]
fn the_words_of_a_diagram_are_escaped_and_cannot_close_the_picture() {
    let mut d = one();
    d.alt = "A <b>\"bold\"</b> & more".to_string();
    d.columns[0].boxes[0].label = "<script>x</script>".to_string();
    let svg = svg_html(&d);
    assert!(!svg.contains("<script>") && !svg.contains("<b>"), "{svg}");
    assert!(svg.contains("aria-label=\"A &lt;b&gt;&quot;bold&quot;&lt;/b&gt; &amp; more\""), "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1);
}

#[test]
fn a_diagram_reads_from_the_toml_of_the_pages() {
    #[derive(Deserialize)]
    struct Holder {
        diagram: Diagram,
    }
    let held: Holder = toml::from_str(
        r#"
[diagram]
alt = "Two boxes."

[[diagram.column]]
title = "Mode"
[[diagram.column.box]]
label = "A"
note = "first"

[[diagram.column.box]]
label = "B"
via = "then"
"#,
    )
    .expect("the spec parses");
    assert_eq!(held.diagram.columns.len(), 1);
    assert_eq!(held.diagram.columns[0].title.as_deref(), Some("Mode"));
    assert_eq!(held.diagram.columns[0].boxes[1].via.as_deref(), Some("then"));
    assert!(validate(&held.diagram).is_empty(), "{:?}", validate(&held.diagram));
}
