use super::*;

#[test]
fn plain_words_stay_as_they_are() {
    assert_eq!(quote("www.example.org"), "www.example.org");
    assert_eq!(quote("root@198.51.100.31:2222"), "root@198.51.100.31:2222");
    assert_eq!(quote("SHA256:abc+def/ghi="), "SHA256:abc+def/ghi=");
}

#[test]
fn a_word_with_a_space_or_a_quote_is_put_in_single_quotes() {
    assert_eq!(quote("my site"), "'my site'");
    assert_eq!(quote("it's"), "'it'\\''s'");
    assert_eq!(quote(""), "''");
    assert_eq!(quote("a;b"), "'a;b'");
    assert_eq!(quote("$(x)"), "'$(x)'");
}

#[test]
fn a_line_is_the_program_the_words_and_the_quoted_arguments() {
    let line = Line::new("azproxy").word("rollout").number("--version", 8).flag("--site", "my site").flag("--network", "main").finish();
    assert_eq!(line, "azproxy rollout --version 8 --site 'my site' --network main");
}
