//! A page of a few kilobytes that would grow to gigabytes, or keep the reader busy for minutes,
//! is read within the limits of `azul_css::limits`.

#![cfg(feature = "css_parser")]

mod measured;

use std::time::Duration;

use azul_core::xml::{
    html::{parse_html_nodes, parse_html_nodes_within},
    Xml, XmlNodeChild,
};
use azul_css::limits::{ContentLimits, Extent, Limit};
use measured::{within, MB};

/// Minutes without the limits, well under a second with them (an unoptimised build included).
const SOON: Duration = Duration::from_secs(20);

/// How many elements and texts are in `nodes`.
fn count(nodes: &[XmlNodeChild]) -> usize {
    let mut waiting: Vec<&XmlNodeChild> = nodes.iter().collect();
    let mut count = 0;
    while let Some(node) = waiting.pop() {
        count += 1;
        if let XmlNodeChild::Element(element) = node {
            waiting.extend(element.children.as_ref());
        }
    }
    count
}

/// `url(` 25,000 times and one bracket at the end: every one of them was read to that bracket and
/// kept, 1.25 GB of addresses for a style of 100 KB.
#[test]
fn a_style_of_unclosed_urls_does_not_become_gigabytes() {
    for opening in ["url(", "@import url(", "url( ", "@import url( "] {
        let page = format!("<style>{})</style>", opening.repeat(25_000));
        let found = within(SOON, 60 * MB, move || {
            let page = Xml {
                root: parse_html_nodes(&page).into(),
            };
            page.scan_external_resources().len()
        });
        assert!(found <= 25_000, "{found} addresses");
    }
}

/// The same without a bracket: no address, and no search for one from each `url(` to the end.
#[test]
fn a_style_of_urls_that_never_end_has_no_address() {
    for opening in ["url(", "@import url("] {
        let page = format!("<style>{}</style>", opening.repeat(500_000));
        let found = within(SOON, 200 * MB, move || {
            let page = Xml {
                root: parse_html_nodes(&page).into(),
            };
            page.scan_external_resources().len()
        });
        assert_eq!(found, 0);
    }
}

/// 500 different `<font>`s in the first paragraph: each of the 25,000 paragraphs after it opened
/// all of them again, 12 million elements for a mail of 100 KB.
#[test]
fn fonts_that_every_paragraph_opens_again_end_at_the_limit() {
    let mut page = String::from("<p>");
    for number in 0..500 {
        page.push_str(&format!("<font color=#{number:06}>"));
    }
    page.push_str(&"<p>x".repeat(25_000));

    let limits = ContentLimits::standard();
    let (nodes, extent) = within(SOON, 400 * MB, move || {
        let (nodes, extent) = parse_html_nodes_within(&page, &limits);
        (count(&nodes), extent)
    });
    assert!(nodes <= limits.nodes, "{nodes} nodes");
    assert_eq!(extent, Extent::Cut(Limit::Nodes));
}

/// The same with few elements and a long attribute: 200,000 nodes would hold 100 KB each.
#[test]
fn a_long_attribute_that_every_paragraph_repeats_ends_at_the_limit() {
    let page = format!(
        "<p><font color={}>{}",
        "a".repeat(100_000),
        "<p>x".repeat(100_000)
    );
    let extent = within(SOON, 400 * MB, move || {
        parse_html_nodes_within(&page, &ContentLimits::standard()).1
    });
    assert_eq!(extent, Extent::Cut(Limit::Nodes));
}

/// 200,000 attributes in one tag: each was compared with all before it, 20 billion comparisons.
#[test]
fn two_hundred_thousand_attributes_are_not_compared_with_each_other() {
    let limits = ContentLimits::standard();
    // In one tag, and one each in many `<body>`s: the first one gets the attributes of the others.
    let mut one_tag = String::from("<div");
    let mut many_bodies = String::new();
    for number in 0..200_000 {
        one_tag.push_str(&format!(" a{number}"));
        many_bodies.push_str(&format!("<body a{number}>"));
    }
    one_tag.push_str(">x</div>");
    for page in [one_tag, many_bodies] {
        let most = within(SOON, 400 * MB, move || {
            let nodes = parse_html_nodes(&page);
            let mut waiting: Vec<&XmlNodeChild> = nodes.iter().collect();
            let mut most = 0;
            while let Some(node) = waiting.pop() {
                if let XmlNodeChild::Element(element) = node {
                    most = most.max(element.attributes.as_ref().len());
                    waiting.extend(element.children.as_ref());
                }
            }
            most
        });
        assert_eq!(most, limits.attributes);
    }
}

/// What a person writes meets no limit: a long letter is read to its end.
#[test]
fn a_long_letter_is_read_to_its_end() {
    let page =
        "<p style=\"margin:0\"><font color=#333333>A line of a letter.</font></p>\n".repeat(10_000);
    let (nodes, extent) = parse_html_nodes_within(&page, &ContentLimits::standard());
    assert_eq!(extent, Extent::Whole);
    assert!(count(&nodes) >= 30_000);
}
