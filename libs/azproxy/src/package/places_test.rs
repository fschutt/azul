use super::*;

/// The place of the first `X1` in a file.
fn place(path: &str, text: &str) -> Place {
    let at = text.find("X1").unwrap();
    let from = text[..at].rfind('\n').map_or(0, |line| line + 1);
    let to = text[at..].find('\n').map_or(text.len(), |line| at + line);
    Places::new(text.as_bytes(), Lang::of(path)).at((from, to), at)
}

#[test]
fn a_word_in_php_is_code_a_text_or_beside_it() {
    for (text, want) in [
        ("<?php $a = X1;", Place::Code),
        ("<?php f('b', X1);", Place::Code),
        ("<?php $a = \"pw=X1 host=b\";", Place::Text),
        ("<?php $a = <<<EOT\npassword=X1\nEOT;\n", Place::Text),
        ("<?php // pw: X1\n", Place::Prose),
        ("<?php /* a\n pw: X1 */", Place::Prose),
        ("<?php $a = 1; ?>\n<p>X1</p>", Place::Prose),
        ("; settings\npassword = X1\n", Place::Prose),
        ("<?php $a = 1; ?>\n<script>\nvar b = {token: X1};\n</script>", Place::Code),
        ("<?php $a = 1; ?>\n<script>\nvar b = 'token=X1';\n</script>", Place::Text),
        ("<?php $a = 1; ?>\n<script src=\"a.js\"></script>\n<p>X1</p>", Place::Prose),
    ] {
        assert_eq!(place("a.php", text), want, "{text}");
    }
    assert_eq!(place("include/config.inc", "password = X1\n"), Place::Prose);
}

#[test]
fn a_word_in_a_script_and_in_a_style_sheet() {
    for (text, want) in [
        ("a = {token: X1}", Place::Code),
        ("a = 'don\\'t' + X1", Place::Code),
        ("a = '/x?token=X1&b'", Place::Text),
        ("a = 1; // token: X1", Place::Prose),
        ("a = 1; /* b */ c = X1", Place::Code),
        ("a = 1; /* token: X1 */", Place::Prose),
        (" * token: X1", Place::Prose),
        ("a = 'http://b'; c = X1", Place::Code),
    ] {
        assert_eq!(place("a.js", text), want, "{text}");
    }
    assert_eq!(place("a.css", ".a:before{X1}"), Place::Code);
    assert_eq!(place("a.css", "/* pw: X1 */"), Place::Prose);
    assert_eq!(place("a.js", &format!("{}'X1'", "a;".repeat(LONG_LINE))), Place::Code);
}

#[test]
fn a_page_is_prose_but_for_its_scripts() {
    for (text, want) in [
        ("<p>Kennwort: X1</p>", Place::Prose),
        ("<!-- Kennwort: X1 -->", Place::Prose),
        ("<SCRIPT type=\"text/javascript\">\nlogin(a, X1);\n</SCRIPT>", Place::Code),
        ("<script>\na = 1;\n</script>\nX1", Place::Prose),
        ("<script>\na = 1; // pw: X1\n", Place::Prose),
    ] {
        assert_eq!(place("a.html", text), want, "{text}");
    }
}

#[test]
fn a_quote_that_ends_a_text_opens_none() {
    let php = "<?php $u = '?token=' . $t . '&b=1'; $s = \"SET PASSWORD = 'abc'\";";
    let mut places = Places::new(php.as_bytes(), Lang::Php);
    let line = (0, php.len());
    let quotes: Vec<bool> = php.bytes().enumerate().filter(|(_, byte)| matches!(byte, b'\'' | b'"')).map(|(at, _)| places.opens(line, at)).collect();
    assert_eq!(quotes, [true, false, true, false, true, true, true, false]);
    let script = "u = '?token=' + t + '&b'";
    let mut places = Places::new(script.as_bytes(), Lang::Script);
    assert_eq!([4, 12, 20].map(|at| places.opens((0, script.len()), at)), [true, false, true]);
}
