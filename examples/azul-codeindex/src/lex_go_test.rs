use super::lex_go::*;
use super::limits::Limits;
use super::tok::*;

fn lex(s: &str) -> Vec<Tok> {
    let mut v = Vec::new();
    lex_go(s.as_bytes(), &Limits::default(), &mut v);
    v
}

fn texts(s: &str) -> Vec<String> {
    lex(s).iter().map(|t| s[t.start as usize..t.end as usize].to_string()).collect()
}

#[test]
fn tokens_of_a_function() {
    assert_eq!(texts("func (s *Server) Run(ctx context.Context) error {\n\treturn nil\n}"), vec!["func", "(", "s", "*", "Server", ")", "Run", "(", "ctx", "context", ".", "Context", ")", "error", "{", "return", "nil", "}"]);
}

#[test]
fn comments_are_tokens_and_hide_their_content() {
    let t = lex("// line\n/* block\nmore */ x");
    assert_eq!(t.iter().map(|t| t.kind).collect::<Vec<_>>(), vec![T::DocOuter, T::DocOuter, T::Ident]);
    assert_eq!(t[2].line, 2);
}

#[test]
fn strings_runes_and_raw_strings() {
    assert_eq!(texts("a := \"x // y\" + `raw\nline` + 'c' + '\\n'"), vec!["a", ":=", "\"x // y\"", "+", "`raw\nline`", "+", "'c'", "+", "'\\n'"]);
    let t = lex("`raw\nline` x");
    assert_eq!(t[1].line, 1);
}

#[test]
fn variadics_and_define() {
    assert_eq!(texts("f(xs ...int); x := 1"), vec!["f", "(", "xs", "...", "int", ")", ";", "x", ":=", "1"]);
    assert_eq!(texts("1.5e-3 0x1p-2 .5"), vec!["1.5e-3", "0x1p-2", ".5"]);
}

#[test]
fn bad_input_never_panics() {
    for n in [&b"\""[..], b"`", b"/*", b"'", b"'\\", b"\xff\xfe", b"", b"\n", b"\"abc\ndef\"", b"0x", b"..", b"."] {
        let mut v = Vec::new();
        lex_go(n, &Limits::default(), &mut v);
    }
    let src = "package a\nfunc f(x int) string { return `x` + \"y\" /* c */ }\n";
    for cut in 0..src.len() {
        let mut v = Vec::new();
        lex_go(&src.as_bytes()[..cut], &Limits::default(), &mut v);
    }
}
