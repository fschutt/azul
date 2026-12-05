// Tests of blog_header.rs. This file is the body of the module `blog_header_test`.

use super::*;

fn split_str(text: &str) -> Result<(Header, &str), String> {
    split(text, &SiteMap::embedded())
}

#[test]
fn a_post_without_a_header_comes_back_whole() {
    let text = "# Title\n\nText.\n";
    assert_eq!(split_str(text).unwrap(), (Header::default(), text));
    assert_eq!(split_str("").unwrap(), (Header::default(), ""));
}

#[test]
fn a_rule_of_four_dashes_is_not_a_header() {
    let text = "----\nshow-email: true\n----\n";
    assert_eq!(split_str(text).unwrap(), (Header::default(), text));
}

#[test]
fn show_email_true_means_the_blog() {
    let (header, body) = split_str("---\nshow-email: true\n---\n# Title\n\nText.\n").unwrap();
    assert_eq!(header.show_email.as_deref(), Some("blog"));
    assert_eq!(body, "# Title\n\nText.\n");
}

#[test]
fn show_email_may_name_a_product() {
    let map = SiteMap::embedded();
    let product = &map.products[0].id;
    let (header, _) = split_str(&format!("---\nshow-email: {product}\n---\nText\n")).unwrap();
    assert_eq!(header.show_email.as_deref(), Some(product.as_str()));
}

#[test]
fn show_email_false_is_no_form() {
    let (header, body) = split_str("---\nshow-email: false\n---\nText\n").unwrap();
    assert_eq!(header.show_email, None);
    assert_eq!(body, "Text\n");
}

#[test]
fn blank_lines_comments_spaces_and_windows_line_ends_are_fine() {
    let text = "\u{feff}---  \r\n# a comment\r\n\r\n  show-email :  true  \r\n---\r\nBody\r\n";
    let (header, body) = split_str(text).unwrap();
    assert_eq!(header.show_email.as_deref(), Some("blog"));
    assert_eq!(body, "Body\r\n");
}

#[test]
fn a_header_with_nothing_in_it_is_fine() {
    let (header, body) = split_str("---\n---\nText").unwrap();
    assert_eq!(header, Header::default());
    assert_eq!(body, "Text");
}

#[test]
fn every_mistake_is_an_error_with_its_line() {
    let cases = [
        ("---\nshow-mail: true\n---\n", "header line 2: unknown key `show-mail`"),
        ("---\nshow-email: yes\n---\n", "header line 2: `show-email: yes` is not"),
        ("---\nshow-email: True\n---\n", "header line 2"),
        ("---\nshow-email: nonsense-product\n---\n", "header line 2"),
        ("---\nshow-email: true\nshow-email: false\n---\n", "header line 3: `show-email` is given twice"),
        ("---\n\njust text\n---\n", "header line 3: expected `key: value`"),
        ("---\nshow-email: true\n# Title\n", "not closed"),
        ("---\n", "not closed"),
    ];
    for (text, expected) in cases {
        let error = split_str(text).unwrap_err();
        assert!(error.contains(expected), "{text:?} gave {error:?}, expected {expected:?}");
    }
}

#[test]
fn the_error_lists_the_keys() {
    assert!(split_str("---\nx: y\n---\n").unwrap_err().contains("show-email"));
}
