//! A PDF writer finds the links of a page in the text of the page.
//!
//! Every cluster of a paged `TextLayout` names the DOM node of the text it was shaped from
//! (`source_node_id`). printpdf walks up its own DOM from that node to an `<a href>`, and
//! from an element with an `id` down to the first cluster of its text, so the display list
//! carries no item for a link and no copy of an `href`. These tests hold the layout to what
//! that needs: the clusters of a link's text name the text node inside the `<a>`, on every
//! page the link reaches, once each.
//!
//! The text is set in `Azul Mock Mono` at 20 px: every glyph is 10 px wide, every line 20 px
//! tall, 30 lines to an 800 x 600 page.

use azul_core::{
    dom::{Dom, NodeType},
    id::NodeId,
    styled_dom::StyledDom,
};
use azul_layout::{
    solver3::display_list::DisplayList,
    text3::cache::{ShapedItem, UnifiedLayout},
    xml::DomXmlExt,
};

use crate::text_rig::{export, text_layouts, MONO};

fn html(body: &str) -> String {
    format!(
        "<html><head><style>* {{ margin: 0; padding: 0; }} \
         body {{ font-family: \"{MONO}\"; font-size: 20px; line-height: 20px; color: #000000; }}\
         </style></head><body>{body}</body></html>"
    )
}

/// The document as the export parses it, to find the ids of its nodes.
fn dom(body: &str) -> StyledDom {
    Dom::from_xml_string(html(body))
}

/// The first text node whose parent is an element of a type `ty` accepts.
fn text_inside(dom: &StyledDom, ty: fn(&NodeType) -> bool) -> NodeId {
    let nodes = dom.node_data.as_container();
    let hierarchy = dom.node_hierarchy.as_container();
    (0..dom.node_data.len())
        .map(NodeId::new)
        .find(|id| {
            nodes[*id].is_text_node()
                && hierarchy[*id]
                    .parent_id()
                    .is_some_and(|p| ty(nodes[p].get_node_type()))
        })
        .expect("the element holds a text node")
}

/// The clusters of `page` shaped from `node`: `(source run, start byte, line)`.
fn clusters_of(page: &DisplayList, node: NodeId) -> Vec<(u32, u32, usize)> {
    text_layouts(page)
        .iter()
        .flat_map(|layout: &UnifiedLayout| layout.items.clone())
        .filter_map(|item| match &item.item {
            ShapedItem::Cluster(c) if c.source_node_id == Some(node) => Some((
                c.source_cluster_id.source_run,
                c.source_cluster_id.start_byte_in_run,
                item.line_index,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_clusters_of_a_link_name_the_text_node_inside_it() {
    let body = r#"<p>ab <a href="https://example.com/x">link</a> cd</p>"#;
    let link = text_inside(&dom(body), |t| matches!(t, NodeType::A));
    let pages = export(&html(body)).pages;
    assert_eq!(pages.len(), 1);
    // "link": four glyphs, four clusters, and none of "ab " or " cd".
    assert_eq!(clusters_of(&pages[0], link).len(), 4);
}

#[test]
fn a_link_cut_by_a_page_break_names_its_text_node_on_both_pages() {
    // Room for two lines under the spacer: the third line of the link starts page 2.
    let body = r#"<div style="height: 560px"></div>
        <p style="width: 100px">go <a href="https://example.com/p">one two three four five six</a> end</p>"#;
    let link = text_inside(&dom(body), |t| matches!(t, NodeType::A));
    let pages = export(&html(body)).pages;
    assert!(pages.len() >= 2, "the paragraph reaches the second page");
    let first = clusters_of(&pages[0], link);
    let second = clusters_of(&pages[1], link);
    assert!(!first.is_empty() && !second.is_empty(), "{first:?} / {second:?}");
    // A cluster is on one page only: the page break cuts between lines, not through one.
    let mut all: Vec<_> = first.iter().chain(&second).map(|c| (c.0, c.1)).collect();
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), count, "a cluster of the link is on both pages");
    let lines = |c: &[(u32, u32, usize)]| {
        let mut l: Vec<_> = c.iter().map(|c| c.2).collect();
        l.dedup();
        l
    };
    assert_eq!(lines(&first).len(), 2, "two lines of it on page 1: {first:?}");
}

#[test]
fn the_text_of_a_target_is_on_the_page_its_element_begins_on() {
    let body = r##"<p>see <a href="#tall">the tall one</a></p>
        <div style="height: 1000px"></div>
        <div id="tall" style="height: 700px">tall</div>"##;
    let tall = text_inside(&dom(body), |t| matches!(t, NodeType::Div));
    let pages = export(&html(body)).pages;
    // `#tall` begins at y = 1020: page 2 (600..1200).
    let on: Vec<usize> = (0..pages.len())
        .filter(|i| !clusters_of(&pages[*i], tall).is_empty())
        .collect();
    assert_eq!(on, vec![1], "the text of #tall is on page 2 only");
}
