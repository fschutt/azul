//! Lines without a character in a long text: which one a point is on, and what it costs to ask.

use std::{collections::HashMap, sync::Arc};

use rust_fontconfig::FcFontCache;

use super::{super::*, *};
use crate::font_traits::FontManager;

/// `rows` lines of "Zeile", each with an empty line under it, as typing leaves them: a run, a break, an
/// empty run, a break. Answers the layout and its empty runs.
fn text_with_empty_lines(rows: u32) -> (UnifiedLayout, BTreeSet<u32>) {
    let mut fm = FontManager::<azul_css::props::basic::FontRef>::new(FcFontCache::default()).expect("a font manager");
    let selectors = vec![rust_fontconfig_selector()];
    let key = FontChainKey::from_selectors(&selectors);
    let chain = resolve_chain_on_miss(&key, &fm.fc_cache, &fm.settings);
    let mut chains = HashMap::new();
    chains.insert(key.clone(), chain.clone());
    let mut resolved = crate::solver3::getters::ResolvedFontChains::default();
    resolved.chains.insert(FontChainKeyOrRef::Chain(key), chain);
    let loader = crate::text3::default::PathLoader::new();
    let failed = fm.load_missing_for_chains(&resolved, |bytes, index| loader.load_font_shared(bytes, index));
    assert!(failed.is_empty(), "premise: the mock face loads: {failed:?}");
    let style = Arc::new(StyleProperties {
        font_stack: FontStack::Stack(selectors),
        font_size_px: 20.0,
        ..StyleProperties::default()
    });
    let run = |text: &str| {
        InlineContent::Text(StyledRun {
            text: Arc::from(text),
            style: Arc::clone(&style),
            logical_start_byte: 0,
            source_node_id: None,
        })
    };
    let line_break = |at: usize| {
        InlineContent::LineBreak(InlineBreak { break_type: BreakType::Hard, clear: ClearType::None, content_index: at })
    };
    let mut content = Vec::new();
    let mut blank = BTreeSet::new();
    for _ in 0..rows {
        content.push(run("Zeile"));
        content.push(line_break(content.len()));
        blank.insert(u32::try_from(content.len()).expect("a short text"));
        content.push(run(""));
        content.push(line_break(content.len()));
    }
    content.push(run("Ende"));
    let fragments = vec![LayoutFragment { id: "main".to_string(), constraints: UnifiedConstraints::default() }];
    let flow = TextShapingCache::new()
        .layout_flow(&content, &[], &fragments, &chains, &fm.fc_cache, &fm.get_loaded_fonts(), &mut None)
        .expect("the text lays out");
    let layout = flow.fragment_layouts.values().next().expect("a fragment").clone();
    (UnifiedLayout::clone(&layout), blank)
}

fn rust_fontconfig_selector() -> FontSelector {
    FontSelector { family: "Azul Mock Mono".to_string(), ..FontSelector::default() }
}

#[test]
fn a_point_on_an_empty_line_is_that_lines_caret_and_one_on_text_is_none() {
    let rows = 12_u16;
    let (layout, blank) = text_with_empty_lines(u32::from(rows));
    // The distance of two lines, which is not the height of their glyphs.
    let top_of = |line: usize| {
        layout.text_clusters().find(|(item, _)| item.line_index == line).map(|(item, _)| item.position.y).expect("text")
    };
    let (top, height) = (top_of(0), (top_of(2) - top_of(0)) / 2.0);
    let runs: Vec<u32> = blank.iter().copied().collect();
    for row in 0..rows {
        let at = |line: f32| layout.blank_line_at(LogicalPosition { x: 3.0, y: top + (line + 0.5) * height }, &blank);
        let row_f = f32::from(row);
        assert_eq!(at(2.0 * row_f), None, "row {row} has text");
        let caret = at(2.0f32.mul_add(row_f, 1.0)).expect("the empty line");
        assert_eq!(caret.cluster_id.source_run, runs[usize::from(row)], "row {row}");
        let rect = layout.blank_line_rect(&caret).expect("a place");
        assert!((rect.origin.y - (2.0f32.mul_add(row_f, 1.0)).mul_add(height, top)).abs() < 0.5, "row {row}: {rect:?}");
    }
}

/// 30 and 120 lines: what a click measures grows with the text (x4), not with its square (x16).
/// Mutation: a walk over the text for each empty line fails the ratio.
#[test]
fn a_click_in_a_long_text_measures_each_item_a_bounded_number_of_times() {
    let measured = |rows: u32| {
        let (layout, blank) = text_with_empty_lines(rows);
        let calls = || super::super::shaped_items::ITEM_BOUNDS_CALLS.with(core::cell::Cell::get);
        let before = calls();
        assert!(layout.blank_line_at(LogicalPosition { x: 3.0, y: 1.0e6 }, &blank).is_none(), "the last line has text");
        calls() - before
    };
    let (small, large) = (measured(30), measured(120));
    assert!(small > 0 && large < 6 * small, "{large} for 120 lines, {small} for 30");
}
