//! A row with a check box and its words stands under a list. When a line of the list goes and another one comes, the row moves, and its words
//! stay beside the box.
//!
//! The row itself is the same before and after, so a rebuild keeps what it laid out for it. Seen in an app: a group was made, the line "No
//! groups yet" went, the new group came with its details, and further down the box stood without its words (N583).

use azul_core::dom::Dom;

use crate::{
    a_measured_label_flows_its_text_only_at_a_new_width::{assert_lays_out_like_a_fresh_window, node_with_class, rebuild, rect},
    a_one_box_slide_does_not_re_lay_out_the_page::window,
};

/// What stands above the row, and over the page.
#[derive(Debug, Clone, Copy)]
struct Above {
    groups: usize,
    /// The lines of the details beside the list.
    details: usize,
    /// The question for the name of a new group lies over the page.
    asks: bool,
}

const EMPTY: Above = Above { groups: 1, details: 0, asks: false };
const ASKED: Above = Above { groups: 1, details: 0, asks: true };
const MADE: Above = Above { groups: 2, details: 9, asks: false };

fn words(css: &str, text: &str) -> Dom {
    Dom::create_div().with_css(css).with_child(Dom::create_span_with_text(text))
}

fn stack(direction: &str, css: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div().with_css(&format!("display: flex; flex-direction: {direction}; {css}")).with_children(children.into())
}

fn card(children: Vec<Dom>) -> Dom {
    stack("column", "gap: 8px; padding: 12px; border: 1px solid #888888; flex-shrink: 0; min-width: 0px;", children)
}

/// The box and its words, as the switch of an app has them.
fn check_row() -> Dom {
    let mark = Dom::create_div().with_css("width: 18px; height: 18px; flex-shrink: 0;");
    let label = words("font-size: 14px; flex-grow: 1; min-width: 0px;", "A guest is also in the groups above").with_class("words".into());
    stack("row", "gap: 8px; align-items: center; padding: 4px 2px; min-width: 0px;", vec![mark, label]).with_class("check".into())
}

fn page(above: Above) -> Dom {
    let mut parts = vec![words("flex-shrink: 0;", "New group")];
    if above.groups < 2 {
        parts.push(words("font-size: 12px;", "No groups yet"));
    }
    let list = card((0..above.groups).map(|n| words("", &format!("Group {n}"))).collect());
    let details = match above.details {
        0 => Dom::create_div(),
        lines => card((0..lines).map(|n| stack("row", "gap: 8px;", vec![words("flex-grow: 1;", &format!("Rule {n}")), words("", "Off")])).collect()),
    };
    parts.push(stack(
        "row",
        "gap: 14px; align-items: flex-start; min-width: 0px;",
        vec![
            stack("column", "width: 40%; flex-shrink: 0;", vec![list]),
            stack("column", "flex-grow: 1; min-width: 0px;", vec![details]),
        ],
    ));
    parts.push(card(vec![words("font-weight: bold;", "Guests"), check_row(), words("font-size: 12px;", "A guest of a project is also in its team")]));
    let scrolls = "flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto; padding: 12px 16px 24px 16px; gap: 14px; box-sizing: border-box;";
    let mut body = Dom::create_body()
        .with_css("margin: 0px; height: 100%; display: flex; flex-direction: row;")
        .with_child(words("width: 60px; flex-shrink: 0;", "Side"))
        .with_child(stack("column", scrolls, parts));
    if above.asks {
        body = body.with_child(words("position: absolute; left: 20px; top: 20px; width: 100px;", "Name"));
    }
    Dom::create_html().with_child(body)
}

#[test]
fn n583_the_words_stay_beside_their_box_when_a_group_comes_and_goes() {
    let mut lw = window(page(EMPTY));
    for (step, above) in [ASKED, MADE, Above { asks: true, ..MADE }, EMPTY, MADE, ASKED, EMPTY, Above { groups: 5, details: 30, asks: false }, EMPTY].into_iter().enumerate() {
        rebuild(&mut lw, page(above));
        let what = format!("step {step}, {above:?}");
        let [check, label] = ["check", "words"].map(|class| rect(&lw, node_with_class(&lw, class)));
        assert!(label.origin.x > check.origin.x + 18.0 && label.size.width > 50.0, "{what}: beside the box: {check:?}, {label:?}");
        assert!(label.origin.y >= check.origin.y && label.origin.y < check.origin.y + check.size.height, "{what}: on its line: {check:?}, {label:?}");
        assert_lays_out_like_a_fresh_window(&lw, page(above), &what);
    }
}
