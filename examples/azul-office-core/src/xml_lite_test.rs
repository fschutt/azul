use super::*;

#[test]
fn tags_come_in_order_with_their_names_and_kinds() {
    let xml = r#"<?xml version="1.0"?><!-- a > comment --><root a="1"><c r="A1" s="2"/><v>3</v></root>"#;
    let mut at = 0;
    let mut seen = Vec::new();
    while let Some(tag) = next_tag(xml, at) {
        seen.push((tag.name, tag.closing, tag.empty));
        at = tag.end;
    }
    assert_eq!(
        seen,
        vec![("root", false, false), ("c", false, true), ("v", false, false), ("v", true, false), ("root", true, false)]
    );
}

#[test]
fn a_greater_than_sign_inside_a_quoted_value_does_not_end_the_tag() {
    let xml = r#"<f t="shared" ref="A1:A2">A1&gt;1</f><c r="B2"/>"#;
    let tag = next_tag(xml, 0).unwrap();
    assert_eq!(tag.name, "f");
    let odd = r#"<x v="a>b" w='c>d'>text</x>"#;
    let tag = next_tag(odd, 0).unwrap();
    assert_eq!(tag.text, r#"<x v="a>b" w='c>d'>"#);
    assert_eq!(attr(tag.text, "v"), Some("a>b"));
    assert_eq!(attr(tag.text, "w"), Some("c>d"));
}

#[test]
fn an_attribute_is_found_by_its_whole_name() {
    let tag = r#"<c r="B7" rr="no" s='4' r:id="rId1" t="s">"#;
    assert_eq!(attr(tag, "r"), Some("B7"));
    assert_eq!(attr(tag, "s"), Some("4"));
    assert_eq!(attr(tag, "t"), Some("s"));
    assert_eq!(attr(tag, "r:id"), Some("rId1"));
    assert_eq!(attr(tag, "id"), None);
    assert_eq!(attr(tag, "x"), None);
    assert_eq!(attr_u32(tag, "s"), Some(4));
    assert_eq!(attr_f64(r#"<col width="9.5">"#, "width"), Some(9.5));
    assert!(attr_on(r#"<row hidden="1">"#, "hidden"));
    assert!(attr_on(r#"<row hidden="true">"#, "hidden"));
    assert!(!attr_on(r#"<row hidden="0">"#, "hidden"));
    assert!(!attr_on("<row>", "hidden"));
}

#[test]
fn entities_are_decoded_and_the_rest_is_left_alone() {
    assert_eq!(unescape("a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"), "a & b <c> \"d\" 'e'");
    assert_eq!(unescape("&#65;&#x42;&#X43;"), "ABC");
    assert_eq!(unescape("5 & 6; &unknown; &#xZZ; &"), "5 & 6; &unknown; &#xZZ; &");
    assert!(matches!(unescape("no entity"), Cow::Borrowed(_)));
    // a code point that is no character stays as text
    assert_eq!(unescape("&#xD800;"), "&#xD800;");
}

#[test]
fn the_inner_text_of_an_element_and_its_plain_words() {
    let xml = "<si><r><t>Hello </t></r><r><t>wor&amp;ld</t></r></si><si/>";
    let open = next_tag(xml, 0).unwrap();
    let inner = inner_text(xml, &open).unwrap();
    assert_eq!(plain(inner), "Hello wor&ld");
    let empty = next_tag(xml, xml.rfind("<si/>").unwrap()).unwrap();
    assert_eq!(inner_text(xml, &empty), None);
    assert_eq!(plain("a<b"), "a");
    assert_eq!(plain("plain"), "plain");
}

#[test]
fn text_that_is_no_xml_gives_nothing_and_no_panic() {
    assert_eq!(next_tag("", 0), None);
    assert_eq!(next_tag("no tags", 0), None);
    assert_eq!(next_tag("<unfinished", 0), None);
    assert_eq!(next_tag("<a>", 99), None);
    // a position inside a multi-byte character is no place to start
    assert_eq!(next_tag("é<a>", 1), None);
    assert_eq!(attr("<a b=", "b"), None);
    assert_eq!(attr("<a b='open", "b"), None);
    assert_eq!(plain("<a><b/>text</a>"), "text");
}
