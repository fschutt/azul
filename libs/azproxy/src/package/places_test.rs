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
        ("<?php exit; __halt_compiler();\n[db]\npassword = X1\n", Place::Prose),
        ("<?php $a = 1; ?>\n<script>\nvar b = {token: X1};\n</script>", Place::Code),
        ("<?php $a = 1; ?>\n<script>\nvar b = 'token=X1';\n</script>", Place::Text),
        ("<?php $a = 1; ?>\n<script src=\"a.js\"></script>\n<p>X1</p>", Place::Prose),
        // A `<script` in a text of PHP opens none, and a comment of PHP is none of the script around it.
        ("<?php\necho '<script src=\"a.js\">';\n# DB password: X1\n", Place::Prose),
        ("<script>\nvar a = <?php /* X1 */ echo 'b' ?>;\n</script>", Place::Prose),
        ("<script>\nvar a = '<?php echo \"it's\" ?>', b = X1;\n</script>", Place::Code),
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
        // A comment and a text in backticks go on over their lines, and code follows them.
        ("/*\n  user: shop\n  password: X1\n*/", Place::Prose),
        ("/* a */ b = 1;\n/*\n*/\nc = X1", Place::Code),
        ("run(`\nDB_PASSWORD=X1\n`)", Place::Text),
        ("run(`\na${b ? `c${d}` : {e: '}'}.f}\nDB_PASSWORD=X1\n`)", Place::Text),
        ("run(`\na${X1}\n`)", Place::Code),
        ("run(`\na\n`); b = X1", Place::Code),
        ("a = 'b\\\nc X1'", Place::Text),
        // A quote in a regular expression opens no text, and a sign that divides is none.
        ("a = s.replace(/'/g, 'b') + X1", Place::Code),
        ("a = s.replace(/[/']/g, \"b\"); // X1", Place::Prose),
        ("return /\"/.test(X1)", Place::Code),
        ("a = b / c; d = 'e' / X1", Place::Code),
        ("a = i++ / 2 + '/' + X1", Place::Code),
        // Nobody knows where a line stands whose quotes do not come in pairs; the next line is read as any other.
        ("return <p>Don't ask</p>; const x = {password: X1};", Place::Unknown),
        ("return <p>Don't ask</p>;\nconst x = {password: X1};", Place::Code),
        ("a = `b; c = X1", Place::Unknown),
    ] {
        assert_eq!(place("a.js", text), want, "{text}");
    }
    assert_eq!(place("a.css", ".a:before{X1}"), Place::Code);
    assert_eq!(place("a.css", "/* pw: X1 */"), Place::Prose);
    // `//` is no comment in `.css`: it must not hide the start of one. In `.scss` it is one.
    assert_eq!(place("a.css", "@import url(//fonts.a.test/a); /*\n pw: X1\n*/"), Place::Prose);
    assert_eq!(place("a.scss", "$a: 1; // pw: X1"), Place::Prose);
    assert_eq!(place("a.scss", "// Don't share. pw: X1"), Place::Prose);
    // A long line is read as any other.
    let long = "a;".repeat(LONG_LINE);
    assert_eq!(place("a.js", &format!("{long}'X1'")), Place::Text);
    assert_eq!(place("a.css", &format!("{long} /* pw: X1 */")), Place::Prose);
    assert_eq!(place("a.php", &format!("<script>{long}u='?token=X1&b'</script>")), Place::Text);
    assert_eq!(place("a.php", &format!("<script>{long}u=X1</script>")), Place::Code);
}

#[test]
fn a_page_is_prose_but_for_its_scripts() {
    for (text, want) in [
        ("<p>Kennwort: X1</p>", Place::Prose),
        ("<!-- Kennwort: X1 -->", Place::Prose),
        ("<!-- <script> -->\n<p>Kennwort: X1</p>", Place::Prose),
        ("<!--> <script>\nlogin(a, X1);\n</script>", Place::Code),
        ("<SCRIPT type=\"text/javascript\">\nlogin(a, X1);\n</SCRIPT>", Place::Code),
        ("<script>\na = 1;\n</script>\nX1", Place::Prose),
        ("<script>\na = 1; // pw: X1\n", Place::Prose),
    ] {
        assert_eq!(place("a.html", text), want, "{text}");
    }
}

#[test]
fn a_quote_that_ends_a_text_opens_none() {
    use Opening::{Ends, MayEnd, Opens};
    let quotes = |lang: Lang, text: &str| -> Vec<Opening> {
        let mut places = Places::new(text.as_bytes(), lang);
        text.bytes().enumerate().filter(|(_, byte)| matches!(byte, b'\'' | b'"')).map(|(at, _)| places.quote(at)).collect()
    };
    assert_eq!(quotes(Lang::Php, "<?php $u = '?token=' . $t . '&b=1'; $s = \"SET PASSWORD = 'abc'\";"), [Opens, Ends, Opens, Ends, Opens, Opens, Opens, Ends]);
    assert_eq!(quotes(Lang::Script, "u = '?token=' + t + '&b'"), [Opens, MayEnd, Opens, MayEnd]);
    assert_eq!(quotes(Lang::Script, "s.replace(/'/g, 'b'); p = 'c'"), [Opens, Opens, MayEnd, Opens, MayEnd]);
    assert_eq!(quotes(Lang::Script, "<p>Don't</p>; x = {p: 'c'}"), [Opens, Opens, Opens], "nobody knows, so each may open one");
}

/// Each of these would grow with the square of the file, or run off its end.
#[test]
fn a_script_that_is_cut_or_mixed_is_read_to_its_end() {
    let started = azul_storage::testing::Worked::new();
    for piece in ["=/[", "`${", "'", "/*", "`", "${`", "\\", "/", "'\n", "{}`${'a'}`\n", "<script>'"] {
        let text = piece.repeat(200_000 / piece.len());
        for lang in [Lang::Script, Lang::Style, Lang::Page, Lang::Php] {
            let mut places = Places::new(text.as_bytes(), lang);
            for at in [0, text.len() / 2, text.len() - 1] {
                let line = (0, LONG_LINE.min(text.len()));
                // drop: only the end of the reading counts here
                let _ = (places.at(line, at), places.quote(at));
            }
        }
    }
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}
