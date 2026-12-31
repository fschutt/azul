use super::{css, js, svg, Text};

fn less(text: &str) -> Text {
    Text::Smaller(text.to_string())
}

#[test]
fn a_style_sheet_loses_only_comments_and_spaces() {
    let cases = [
        ("a {\n  color : red;\n}\n", "a{color : red}"),
        ("/* x */\n.a  .b,\n.c > .d { margin: 0  auto; }", ".a .b, .c > .d{margin: 0 auto}"),
        ("a/* x */b {  }", "a/**/b{}"),
        (".a /* x */.b {  }", ".a .b{}"),
        ("/*! MIT */\na {  }", "/*! MIT */a{}"),
        // The number of an escape ends with one space, the second is the step to a child.
        (".\\31  .b {  }", ".\\31  .b{}"),
        (".a\\; .b {  }", ".a\\; .b{}"),
        ("a { width: calc( (1px + 2px) * 3 ) ; }", "a{width: calc((1px + 2px) * 3)}"),
        ("a { b: url( x/*y.png ) ; c: \"  /* \" }", "a{b: url(x/*y.png);c: \"  /* \"}"),
        (":root { --a:  x  /* y */ ; --b: { c;  d } }", ":root{--a:  x  /* y */ ;--b: { c;  d } }"),
        ("@media (min-width: 1px)  and (color) { a { b: c; } }", "@media (min-width: 1px) and (color){a{b: c}}"),
    ];
    for (from, to) in cases {
        assert_eq!(css(from), less(to), "{from}");
    }
}

#[test]
fn an_unclear_style_sheet_stays_as_it_is() {
    for text in ["a { b: \"x\n }  ", "a { b: (  ", "a  /* x", "a { b: url( x'y ) }", "a )  {}"] {
        assert_eq!(css(text), Text::Unclear, "{text}");
    }
    for text in ["a{b:c}", ""] {
        assert_eq!(css(text), Text::AlreadySmall, "{text}");
    }
    assert_eq!(css("a  {}/*# sourceMappingURL=x */"), Text::HasMap);
}

#[test]
fn a_script_loses_only_comments_and_spaces() {
    let cases = [
        ("// a\nvar  a = 1; // b\n\n\n  var b\n", "var a = 1;\nvar b\n"),
        // The end of a line ends a statement, also when it stands in a comment.
        ("return /* a\n */ 1  ", "return\n1"),
        ("a/* x */+/* y */+b", "a + +b"),
        ("x = \"//  a\" + '/*  b'   + `//  ${ a  /* c */ + `  ${ {b:  1} }  ` }  c`", "x = \"//  a\" + '/*  b' + `//  ${ a + `  ${ {b: 1} }  ` }  c`"),
        ("a = /[/\"]  x\\//g;   b", "a = /[/\"]  x\\//g; b"),
        ("a = b / c;   d", "a = b / c; d"),
        ("a = 1./2, s = \"/  '\";   d", "a = 1./2, s = \"/  '\"; d"),
        ("return /'  /.test(a)   ", "return /'  /.test(a)"),
        ("a = (b) / 2;   c", "a = (b) / 2; c"),
        ("/*! MIT */\na   = 1", "/*! MIT */\na = 1"),
        ("f(.../  '/g)   ", "f(.../  '/g)"),
    ];
    for (from, to) in cases {
        assert_eq!(js(from), less(to), "{from}");
    }
}

#[test]
fn an_unclear_script_stays_as_it_is() {
    for text in ["if (a) /  '/.test(b)", "a = '  \n'", "while (n-->0)   a()", "a   }", "(   a", "`  ${ a  ", "a /* b", "a\u{a0}  b", "#!/bin/node\na   b", "a++ /  2 / 3"] {
        assert_eq!(js(text), Text::Unclear, "{text}");
    }
    assert_eq!(js("a   //# sourceMappingURL=a.map"), Text::HasMap);
}

#[test]
fn a_vector_picture_loses_notes_and_spaces_between_its_tags() {
    assert_eq!(
        svg("<?xml version=\"1.0\"?>\n<!-- Drawn by X -->\n<svg  a=\"1  2\"\n b='>'>\n  <metadata><x/></metadata>\n  <path d=\"M0 0\" />\n</svg>\n"),
        less("<?xml version=\"1.0\"?><svg a=\"1  2\" b='>'><path d=\"M0 0\"/></svg>")
    );
    assert_eq!(svg("<svg><!-- a --><text> a <b/> </text></svg>"), less("<svg><text> a <b/> </text></svg>"));
    assert_eq!(svg("<svg:svg><!-- a --><svg:text><svg:tspan>a</svg:tspan> <svg:tspan>b</svg:tspan></svg:text></svg:svg>"), less("<svg:svg><svg:text><svg:tspan>a</svg:tspan> <svg:tspan>b</svg:tspan></svg:text></svg:svg>"));
    assert_eq!(svg("<svg><!-- License: MIT --></svg>"), Text::AlreadySmall);
    assert_eq!(svg("<svg><text x=\"0\" xml:space=\"preserve\">a  b</text> <tspan> c </tspan></svg>"), Text::AlreadySmall);
    assert_eq!(svg("<svg  viewBox=\"0 0 10 10\"><!-- note --><text x=\"0\" xml:space=\"preserve\">a  b</text> <text>c</text></svg>"), less("<svg viewBox=\"0 0 10 10\"><text x=\"0\" xml:space=\"preserve\">a  b</text> <text>c</text></svg>"));
    assert_eq!(svg("<svg xml:space=\"preserve\" a=\"b"), Text::Unclear);
    assert_eq!(svg("<!DOCTYPE svg [ <!ENTITY a \"b\"> ]>  <svg/>"), Text::Unclear);
    assert_eq!(svg("<svg   a=\"b"), Text::Unclear);
}

/// Taking away twice is taking away once: nothing that was left becomes a comment.
#[test]
fn a_second_time_nothing_is_left_to_take_away() {
    for text in ["a//**/* b */ {  }", "a { b:c;  } /* x */ d  > e { }"] {
        match css(text) {
            Text::Smaller(once) => assert_eq!(css(&once), Text::AlreadySmall, "{once}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}
