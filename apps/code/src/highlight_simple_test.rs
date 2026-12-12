//! The grammars of the files a daily editor meets: Go and YAML from syntect, and the scanners of `simple.rs`
//! for the rest, all through the same highlighter (checkpoints, edits, background walks).

use super::*;

fn of(path: &str) -> Highlighter {
    Highlighter::new(Grammar::load(), path, "")
}

fn source(text: &str) -> impl Fn(usize) -> String {
    let lines: Vec<String> = text.split('\n').map(String::from).collect();
    move |i| lines.get(i).cloned().unwrap_or_default()
}

fn kind_at(spans: &[CodeSpan], byte: u32) -> TokenKind {
    spans.iter().find(|s| s.start <= byte && byte < s.end).map_or(TokenKind::Plain, |s| s.kind)
}

#[test]
fn every_file_of_a_go_and_container_project_has_a_grammar() {
    for (path, language) in [
        ("cmd/server/main.go", "Go"),
        ("deploy/app.yaml", "YAML"),
        ("deploy/app.yml", "YAML"),
        ("go.mod", "Go Module"),
        ("go.work", "Go Module"),
        ("build/Dockerfile", "Dockerfile"),
        ("Dockerfile.dev", "Dockerfile"),
        ("api/v1/user.proto", "Protocol Buffers"),
        ("charts/app/templates/deployment.yaml", "Helm Template"),
        ("charts/app/templates/_helpers.tpl", "Helm Template"),
        ("Cargo.toml", "TOML"),
        ("Cargo.lock", "TOML"),
        ("src/main.rs", "Rust"),
        ("README.md", "Markdown"),
    ] {
        assert_eq!(of(path).language(), language, "{path}");
    }
    assert_eq!(of("charts/app/values.yaml").language(), "YAML", "values are plain YAML, only templates are Helm");
}

#[test]
fn go_has_keywords_functions_and_strings() {
    let mut h = of("main.go");
    let text = "func main() {\n\tfmt.Println(\"hi\") // greet\n}";
    let src = source(text);
    let first = h.line_spans(0, &src).expect("near");
    assert_eq!(kind_at(&first, 0), TokenKind::Keyword, "{first:?}");
    let second = h.line_spans(1, &src).expect("near");
    let quote = text.lines().nth(1).and_then(|l| l.find('"')).expect("a string") as u32;
    assert_eq!(kind_at(&second, quote + 1), TokenKind::StringLiteral, "{second:?}");
    let comment = text.lines().nth(1).and_then(|l| l.find("//")).expect("a comment") as u32;
    assert_eq!(kind_at(&second, comment + 3), TokenKind::Comment, "{second:?}");
}

#[test]
fn yaml_has_keys_and_comments() {
    let mut h = of("deploy/app.yaml");
    let src = source("name: app # the name\nreplicas: 3");
    let first = h.line_spans(0, &src).expect("near");
    assert_ne!(kind_at(&first, 0), TokenKind::Plain, "the key is coloured: {first:?}");
    assert_eq!(kind_at(&first, 12), TokenKind::Comment, "{first:?}");
}

#[test]
fn a_simple_scanner_goes_through_the_same_walk_as_syntect() {
    let mut h = of("Cargo.toml");
    let src = source("[package]\nname = \"azul\"\nversion = 1");
    let first = h.line_spans(0, &src).expect("near");
    assert_eq!(kind_at(&first, 1), TokenKind::Heading, "{first:?}");
    let second = h.line_spans(1, &src).expect("near");
    assert_eq!(kind_at(&second, 0), TokenKind::Tag, "{second:?}");
    assert_eq!(kind_at(&second, 8), TokenKind::StringLiteral, "{second:?}");
    assert!(h.is_cached(0) && h.is_cached(1), "the lines are cached like any other");
}

#[test]
fn an_edit_that_closes_a_toml_string_recolours_the_lines_below() {
    let mut lines: Vec<String> = (0..200).map(|i| format!("k{i} = {i}")).collect();
    lines[10] = "s = \"\"\"".to_string();
    let first = lines.join("\n");
    let mut h = of("a.toml");
    let spans = h.line_spans(150, &source(&first)).expect("within the sync limit");
    assert_eq!(kind_at(&spans, 0), TokenKind::StringLiteral, "line 150 is inside the string");
    lines[10] = "s = 1".to_string();
    let second = lines.join("\n");
    h.edited(10, 1, 1);
    let spans = h.line_spans(150, &source(&second)).expect("near");
    assert_eq!(kind_at(&spans, 0), TokenKind::Tag, "the string is gone: {spans:?}");
}

#[test]
fn a_background_walk_carries_a_scanner_state_over_many_lines() {
    let mut lines: Vec<String> = (0..4000).map(|i| format!("# comment {i}")).collect();
    lines[0] = "/* open".to_string();
    let text = lines.join("\n");
    let src = source(&text);
    let mut h = of("big.proto");
    assert!(h.line_spans(3999, &src).is_none(), "too far below anything known for the UI thread");
    let result = h.job_for(3999, &src).run();
    assert!(h.adopt(result));
    let spans = h.line_spans(3999, &src).expect("near a checkpoint now");
    assert_eq!(kind_at(&spans, 0), TokenKind::Comment, "the block comment of line 0 is still open: {spans:?}");
}
