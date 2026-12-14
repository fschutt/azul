//! PROBE: throwaway, never landed. Does a widget build its DOM for every item it is given, or only for a window?
//! Every line that starts with `PROBE` is a result the report quotes:
//! `PROBE <widget> n=<N> build_ms=<..> styled_ms=<..> nodes=<..>`.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Instant,
};

use azul_core::{
    dom::{Dom, DomVec},
    refany::RefAny,
    styled_dom::StyledDom,
};
use azul_css::{AzString, StringVec};

use super::{
    chart::{Chart, ChartKind, ChartPoint, ChartPointVec, ChartSeries},
    code_view::{lines_dom, resolve, CodeView, CodeViewDataSourceCallbackType, CodeViewLine},
    combobox::ComboBox,
    icon_grid::{IconGrid, IconGridDataSourceCallbackType, IconGridItem},
    list_view::{ListView, ListViewRow, ListViewRowVec},
    summary_list::{SummaryList, SummaryRow, SummaryRowVec},
    thumbnail_strip::{ThumbnailItem, ThumbnailItemVec, ThumbnailStrip},
    tree_view::{TreeView, TreeViewNode},
};

const NS: [usize; 3] = [1_000, 10_000, 100_000];

/// One measurement: the best of three runs after one warm-up (one run only when the warm-up already took a minute).
struct Out {
    build_ms: f64,
    styled_ms: f64,
    nodes: usize,
    runs: usize,
}

impl Out {
    fn total(&self) -> f64 {
        self.build_ms + self.styled_ms
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// `make` builds the widget (not timed), `build` is its `dom()` (timed), then `StyledDom::create_from_dom` (timed).
fn measure<W>(make: impl Fn() -> W, build: impl Fn(W) -> Dom) -> Out {
    let one = || {
        let w = make();
        let t = Instant::now();
        let dom = std::hint::black_box(build(w));
        let b = ms(t);
        let t = Instant::now();
        let styled = StyledDom::create_from_dom(dom);
        let s = ms(t);
        let nodes = styled.node_count();
        drop(styled);
        (b, s, nodes)
    };
    let (mut b, mut s, nodes) = one();
    if b + s > 60_000.0 {
        return Out { build_ms: b, styled_ms: s, nodes, runs: 1 };
    }
    for _ in 0..3 {
        let (b2, s2, n2) = one();
        assert_eq!(n2, nodes, "the node count changed between runs");
        b = b.min(b2);
        s = s.min(s2);
    }
    Out { build_ms: b, styled_ms: s, nodes, runs: 3 }
}

/// 1k, 10k, then 100k unless the growth from 1k to 10k says 100k would take minutes.
fn sweep(name: &str, case: impl Fn(usize) -> (Out, String)) {
    let mut totals: Vec<f64> = Vec::new();
    for n in NS {
        if n == 100_000 && totals.len() == 2 {
            let ratio = totals[1] / totals[0].max(1.0);
            let predicted = totals[1] * ratio;
            if predicted > 120_000.0 {
                println!("PROBE {name} n={n} SKIPPED (1k {:.1} ms, 10k {:.1} ms: predicted {predicted:.0} ms)", totals[0], totals[1]);
                continue;
            }
        }
        let (o, extra) = case(n);
        println!(
            "PROBE {name} n={n} build_ms={:.2} styled_ms={:.2} nodes={}{}{}",
            o.build_ms,
            o.styled_ms,
            o.nodes,
            if o.runs == 1 { " runs=1" } else { "" },
            extra
        );
        totals.push(o.total());
    }
}

fn texts(prefix: &str, count: usize) -> Vec<AzString> {
    (0..count).map(|i| AzString::from(format!("{prefix} {i}"))).collect()
}

// ---- list_view: rows ----

fn list_view_of(n: usize) -> ListView {
    let rows: Vec<ListViewRow> = (0..n)
        .map(|i| ListViewRow {
            cells: DomVec::from_vec(vec![
                Dom::create_span_with_text(AzString::from(format!("name {i}"))),
                Dom::create_span_with_text(AzString::from(format!("{} KB", i % 977))),
                Dom::create_span_with_text(AzString::from("2026-12-14")),
            ]),
            height: None.into(),
        })
        .collect();
    ListView::create(StringVec::from_vec(vec![
        AzString::from("Name"),
        AzString::from("Size"),
        AzString::from("Date"),
    ]))
    .with_rows(ListViewRowVec::from_vec(rows))
}

#[test]
fn probe_list_view() {
    sweep("list_view", |n| (measure(|| list_view_of(n), |w| w.dom()), String::new()));
}

// ---- tree_view: fully expanded, flat and nested ----

fn tree_flat(n: usize) -> TreeViewNode {
    let mut root = TreeViewNode::new("root").with_expanded(true);
    for i in 1..n {
        root.add_child(TreeViewNode::new(format!("node {i}")));
    }
    root
}

/// A tree of `n` nodes with ten children each (node `i` has the children `10i+1 ..= 10i+10`), every parent expanded
/// (`all == false`: only the root).
fn tree_nested(i: usize, n: usize, all: bool) -> TreeViewNode {
    let mut node = TreeViewNode::new(format!("node {i}")).with_expanded(all || i == 0);
    for c in (10 * i + 1)..=(10 * i + 10) {
        if c < n {
            node.add_child(tree_nested(c, n, all));
        }
    }
    node
}

#[test]
fn probe_tree_view_flat() {
    sweep("tree_view_flat", |n| (measure(|| TreeView::new(tree_flat(n)), |w| w.dom()), String::new()));
}

#[test]
fn probe_tree_view_nested() {
    sweep("tree_view_nested", |n| (measure(|| TreeView::new(tree_nested(0, n, true)), |w| w.dom()), String::new()));
}

/// The contrast: the same tree with every parent but the root collapsed (the app's own way to window a tree).
#[test]
fn probe_tree_view_nested_collapsed() {
    sweep("tree_view_nested_collapsed", |n| {
        (measure(|| TreeView::new(tree_nested(0, n, false)), |w| w.dom()), String::new())
    });
}

// ---- combobox: options (the list is closed) ----

#[test]
fn probe_combobox() {
    sweep("combobox", |n| {
        (measure(|| ComboBox::new(StringVec::from_vec(texts("option", n))), |w| w.dom()), String::new())
    });
}

// ---- icon_grid: N items through the data callback ----

extern "C" fn icon_item(mut data: RefAny, index: usize) -> IconGridItem {
    if let Some(c) = data.downcast_ref::<Arc<AtomicUsize>>() {
        c.fetch_add(1, Ordering::Relaxed);
    }
    IconGridItem::create(AzString::from(format!("Photo {index}.jpg")), AzString::from_const_str("image"))
}

#[test]
fn probe_icon_grid() {
    sweep("icon_grid", |n| {
        let asked = Arc::new(AtomicUsize::new(0));
        let make = || {
            asked.store(0, Ordering::Relaxed);
            IconGrid::create(n, 800.0, 600.0)
                .with_data_source(RefAny::new(asked.clone()), icon_item as IconGridDataSourceCallbackType)
        };
        let o = measure(make, |w| w.dom());
        let extra = format!(" data_callback_calls={}", asked.load(Ordering::Relaxed));
        (o, extra)
    });
}

// ---- summary_list: N total rows, the app hands a window of 40 ----

fn summary_rows(first: usize, count: usize) -> SummaryRowVec {
    SummaryRowVec::from_vec(
        (first..first + count)
            .map(|i| {
                SummaryRow::create(i as u64, AzString::from(format!("Sender {i}")), AzString::from(format!("Subject of mail {i}")))
                    .with_preview(AzString::from("The first line of the mail, as the list shows it."))
                    .with_date(AzString::from("14 Dec"))
            })
            .collect(),
    )
}

#[test]
fn probe_summary_list_window() {
    sweep("summary_list_window40", |n| {
        let first = n / 2;
        (
            measure(|| SummaryList::create(summary_rows(first, 40)).with_window(first, n), |w| w.dom()),
            String::new(),
        )
    });
}

/// The contrast: an app that hands every row (window = the whole list).
#[test]
fn probe_summary_list_all_rows_handed() {
    sweep("summary_list_all_handed", |n| (measure(|| SummaryList::create(summary_rows(0, n)), |w| w.dom()), String::new()));
}

// ---- chart: a line series of N points; a bar chart of N categories ----

fn points(n: usize) -> ChartPointVec {
    ChartPointVec::from_vec(
        (0..n)
            .map(|i| ChartPoint::create(i as f64, ((i as f64) * 0.01).sin() * 50.0 + 50.0 + (i % 7) as f64))
            .collect(),
    )
}

fn line_chart(n: usize, table: bool) -> Chart {
    Chart::create(ChartKind::Line, 800.0, 400.0)
        .with_added_series(ChartSeries::create(AzString::from("series"), points(n)))
        .with_show_table(table)
}

fn bar_chart(n: usize, table: bool) -> Chart {
    Chart::create(ChartKind::Bar, 800.0, 400.0)
        .with_categories(StringVec::from_vec(texts("cat", n)))
        .with_added_series(ChartSeries::create(AzString::from("series"), points(n)))
        .with_show_table(table)
}

#[test]
fn probe_chart_line() {
    sweep("chart_line", |n| (measure(|| line_chart(n, false), |w| w.dom()), String::new()));
}

#[test]
fn probe_chart_line_table() {
    sweep("chart_line_table", |n| (measure(|| line_chart(n, true), |w| w.dom()), String::new()));
}

#[test]
fn probe_chart_bar() {
    sweep("chart_bar", |n| (measure(|| bar_chart(n, false), |w| w.dom()), String::new()));
}

#[test]
fn probe_chart_bar_table() {
    sweep("chart_bar_table", |n| (measure(|| bar_chart(n, true), |w| w.dom()), String::new()));
}

// ---- thumbnail_strip: N items, each with a preview the app built ----

fn thumbnails(n: usize) -> ThumbnailStrip {
    ThumbnailStrip::create(ThumbnailItemVec::from_vec(
        (0..n)
            .map(|i| {
                ThumbnailItem::create(
                    Dom::create_div().with_class(AzString::from(format!("preview-{}", i % 16))),
                    AzString::from(format!("{}", i + 1)),
                    AzString::from(format!("Slide {}", i + 1)),
                )
            })
            .collect(),
    ))
}

#[test]
fn probe_thumbnail_strip() {
    sweep("thumbnail_strip", |n| (measure(|| thumbnails(n), |w| w.dom()), String::new()));
}

// ---- code_view: N lines through the data callback; the view node, and the lines its VirtualView renders ----

extern "C" fn code_line(mut data: RefAny, line: u32) -> CodeViewLine {
    if let Some(c) = data.downcast_ref::<Arc<AtomicUsize>>() {
        c.fetch_add(1, Ordering::Relaxed);
    }
    CodeViewLine::create_plain(AzString::from(format!("    let value_{line} = compute({line}, \"text\");")))
}

fn code_view_of(n: usize, asked: &Arc<AtomicUsize>) -> CodeView {
    asked.store(0, Ordering::Relaxed);
    CodeView::create(n as u32)
        .with_viewport(800.0, 600.0)
        .with_data_source(RefAny::new(asked.clone()), code_line as CodeViewDataSourceCallbackType)
}

#[test]
fn probe_code_view_node() {
    sweep("code_view_node", |n| {
        let asked = Arc::new(AtomicUsize::new(0));
        let o = measure(|| code_view_of(n, &asked), |w| w.dom());
        let extra = format!(" data_callback_calls={}", asked.load(Ordering::Relaxed));
        (o, extra)
    });
}

#[test]
fn probe_code_view_lines() {
    sweep("code_view_lines", |n| {
        let asked = Arc::new(AtomicUsize::new(0));
        let o = measure(|| code_view_of(n, &asked), |w| lines_dom(resolve(w)));
        let extra = format!(" data_callback_calls={}", asked.load(Ordering::Relaxed));
        (o, extra)
    });
}

// ---- the shape of the growth of the chart, at more sizes ----

#[test]
fn probe_chart_curve() {
    for n in [100_usize, 300, 3_000, 30_000, 300_000, 1_000_000] {
        for (name, bar) in [("chart_bar_curve", true), ("chart_line_curve", false)] {
            let o = measure(|| if bar { bar_chart(n, false) } else { line_chart(n, false) }, |w| w.dom());
            println!(
                "PROBE {name} n={n} build_ms={:.2} styled_ms={:.2} nodes={}{}",
                o.build_ms,
                o.styled_ms,
                o.nodes,
                if o.runs == 1 { " runs=1" } else { "" }
            );
        }
    }
}
