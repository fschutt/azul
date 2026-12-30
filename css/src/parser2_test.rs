//! Tests `@page` margin-box skip warnings and axis/feature count caps
//! (`MAX_VARIATION_AXES`, `MAX_FONT_FEATURES`) in `parser2`.

use super::*;
use crate::props::basic::{font::MAX_FONT_FEATURES, font_variation::MAX_VARIATION_AXES};

/// The `MalformedStructure` messages among `warnings`.
fn structure_messages<'a>(warnings: &[CssParseWarnMsg<'a>]) -> Vec<&'a str> {
    warnings
        .iter()
        .filter_map(|w| match &w.warning {
            CssParseWarnMsgInner::MalformedStructure { message } => Some(*message),
            _ => None,
        })
        .collect()
}

/// `@page` margin boxes must emit a warning instead of being silently dropped.
#[test]
fn a_margin_box_in_a_page_rule_is_skipped_with_a_warning() {
    let (css, warnings) = new_from_str(
        "p { width: 1px; } @page { @top-center { content: \"x\"; } } div { height: 2px; }",
    );

    assert_eq!(css.rules.len(), 2, "the rules around the @page rule stand");
    let messages = structure_messages(&warnings);
    assert_eq!(messages.len(), 1, "{warnings:?}");
    assert!(
        messages[0].contains("margin boxes") && messages[0].contains("not supported"),
        "{}",
        messages[0]
    );
}

/// Every margin box is a rule of its own that is skipped: each is reported,
/// whichever of the sixteen it is.
#[test]
fn every_margin_box_is_reported() {
    let (css, warnings) = new_from_str(
        "@page { @top-left { content: \"a\"; } @bottom-center { content: \"b\"; } \
         @left-middle { content: \"c\"; } @right-top { content: \"d\"; } \
         @bottom-right-corner { content: \"e\"; } } div { height: 2px; }",
    );

    assert_eq!(css.rules.len(), 1);
    assert_eq!(structure_messages(&warnings).len(), 5, "{warnings:?}");
}

/// Supported `@page` rules (margins, size, `@footnote`) emit no warnings.
#[test]
fn a_page_rule_with_its_margins_a_size_and_a_footnote_area_is_not_reported() {
    let (_css, warnings) = new_from_str(
        "@page { margin: 2cm; size: A4; @footnote { border-top: 1px solid red; } }",
    );

    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A rule with a page selector is skipped whole, and says so once: its margin
/// boxes are not a second finding.
#[test]
fn a_margin_box_of_a_rule_skipped_whole_is_not_reported_again() {
    let (_css, warnings) =
        new_from_str("@page chapter { @top-center { content: \"x\"; } } div { height: 2px; }");

    let messages = structure_messages(&warnings);
    assert_eq!(messages.len(), 1, "{warnings:?}");
    assert!(messages[0].contains("page selector"), "{}", messages[0]);
}

// font-variation-settings cap (MAX_VARIATION_AXES)

/// `count` distinct axes, `"a000" 0, "a001" 1, ...` (at most a thousand).
fn axes_text(count: usize) -> String {
    (0..count)
        .map(|index| format!("\"a{index:03}\" {index}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The axis counts of the `TooManyVariationAxes` warnings among `warnings`.
fn variation_axes_counts(warnings: &[CssParseWarnMsg<'_>]) -> Vec<usize> {
    warnings
        .iter()
        .filter_map(|w| match &w.warning {
            CssParseWarnMsgInner::TooManyVariationAxes { count, .. } => Some(*count),
            _ => None,
        })
        .collect()
}

/// How many axes each `font-variation-settings` declaration of `css` holds.
fn kept_axes(css: &Css) -> Vec<usize> {
    css.rules
        .as_ref()
        .iter()
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .filter_map(|declaration| match declaration {
            CssDeclaration::Static(CssProperty::FontVariationSettings(value)) => {
                value.get_property().map(|settings| settings.variations().len())
            }
            _ => None,
        })
        .collect()
}

/// The warning the cap earns: the declaration stands with its first axes, and the author is
/// told, once, how many it had and how many a node keeps.
#[test]
fn a_font_variation_list_over_the_cap_is_capped_and_warned_about_once() {
    let written = MAX_VARIATION_AXES + 6;
    let source = format!("p {{ font-variation-settings: {}; }}", axes_text(written));
    let (css, warnings) = new_from_str(&source);

    assert_eq!(variation_axes_counts(&warnings), [written], "{warnings:?}");
    assert_eq!(kept_axes(&css), [MAX_VARIATION_AXES]);
    let message = warnings
        .iter()
        .find(|w| matches!(w.warning, CssParseWarnMsgInner::TooManyVariationAxes { .. }))
        .map(|w| w.warning.to_string())
        .unwrap();
    assert!(
        message.contains("font-variation-settings")
            && message.contains(&written.to_string())
            && message.contains(&MAX_VARIATION_AXES.to_string()),
        "{message}"
    );
    // the warning is no copy of the value: a list of thousands of axes must not be printed
    assert!(message.len() < 200, "{} bytes", message.len());
}

/// Counts distinct tags while ignoring `!important`.
#[test]
fn the_cap_counts_distinct_tags_and_reads_the_value_without_important() {
    let written = MAX_VARIATION_AXES + 1;
    let source = format!(
        "p {{ font-variation-settings: {} !important; }}",
        axes_text(written)
    );
    let (css, warnings) = new_from_str(&source);
    assert_eq!(variation_axes_counts(&warnings), [written], "{warnings:?}");
    assert_eq!(kept_axes(&css), [MAX_VARIATION_AXES]);

    // Repeated tags across 100 entries count as three distinct axes.
    let repeated = (0..100)
        .map(|index| format!("\"a00{}\" {index}", index % 3))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("p {{ font-variation-settings: {repeated}; }}");
    let (css, warnings) = new_from_str(&source);
    assert!(variation_axes_counts(&warnings).is_empty(), "{warnings:?}");
    assert_eq!(kept_axes(&css), [3]);
}

/// Values within the cap, `normal`, or non-list values emit no axis-cap warnings.
#[test]
fn a_font_variation_list_within_the_cap_and_the_values_that_are_no_list_earn_no_warning() {
    for value in [
        axes_text(MAX_VARIATION_AXES),
        axes_text(1),
        "normal".to_string(),
        "inherit".to_string(),
        "\"wght\"".to_string(),
        "var(--axes, \"wght\" 400)".to_string(),
    ] {
        let source = format!("p {{ font-variation-settings: {value}; }}");
        let (_css, warnings) = new_from_str(&source);
        assert!(variation_axes_counts(&warnings).is_empty(), "{value}: {warnings:?}");
    }
}

/// Only `font-variation-settings` has the cap: the same text in another property is not looked at.
#[test]
fn another_property_with_a_long_value_earns_no_axes_warning() {
    let source = format!(
        "p {{ font-feature-settings: {}; }}",
        axes_text(MAX_VARIATION_AXES + 6)
    );
    let (_css, warnings) = new_from_str(&source);
    assert!(variation_axes_counts(&warnings).is_empty(), "{warnings:?}");
}

/// A whole style sheet with the hostile value reads in time proportional to its length.
#[test]
fn a_style_sheet_with_fifty_thousand_axes_in_one_value_is_read_in_bounded_time() {
    let tags: String = (0..50_000_u32)
        .map(|index| {
            let (a, b, c) = (index / 2704, (index / 52) % 52, index % 52);
            let letter = |n: u32| {
                char::from(if n < 26 {
                    b'a' + u8::try_from(n).unwrap()
                } else {
                    b'A' + u8::try_from(n - 26).unwrap()
                })
            };
            format!("\"z{}{}{}\" 1", letter(a), letter(b), letter(c))
        })
        .collect::<Vec<_>>()
        .join(", ");

    let source = format!("p {{ font-variation-settings: {tags}; }}");
    let start = std::time::Instant::now();
    let (css, warnings) = new_from_str(&source);
    let elapsed = start.elapsed();

    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "50,000 axes took {elapsed:?}"
    );
    assert_eq!(variation_axes_counts(&warnings), [50_000], "{} warnings", warnings.len());
    assert_eq!(kept_axes(&css), [MAX_VARIATION_AXES]);
}

// font-feature-settings cap (MAX_FONT_FEATURES)

/// `count` distinct features, `"a000", "a001" 0, "a002" 2, ...` (at most a thousand).
fn features_text(count: usize) -> String {
    (0..count)
        .map(|index| format!("\"a{index:03}\" {}", index % 3))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The feature counts of the `TooManyFontFeatures` warnings among `warnings`.
fn font_features_counts(warnings: &[CssParseWarnMsg<'_>]) -> Vec<usize> {
    warnings
        .iter()
        .filter_map(|w| match &w.warning {
            CssParseWarnMsgInner::TooManyFontFeatures { count, .. } => Some(*count),
            _ => None,
        })
        .collect()
}

/// How many features each `font-feature-settings` declaration of `css` holds.
fn kept_features(css: &Css) -> Vec<usize> {
    css.rules
        .as_ref()
        .iter()
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .filter_map(|declaration| match declaration {
            CssDeclaration::Static(CssProperty::FontFeatureSettings(value)) => {
                value.get_property().map(|settings| settings.features().len())
            }
            _ => None,
        })
        .collect()
}

/// The warning the cap earns: the declaration stands with its first features, and the author is
/// told, once, how many it had and how many a node keeps.
#[test]
fn a_font_feature_list_over_the_cap_is_capped_and_warned_about_once() {
    let written = MAX_FONT_FEATURES + 6;
    let source = format!("p {{ font-feature-settings: {}; }}", features_text(written));
    let (css, warnings) = new_from_str(&source);

    assert_eq!(font_features_counts(&warnings), [written], "{warnings:?}");
    assert_eq!(kept_features(&css), [MAX_FONT_FEATURES]);
    let message = warnings
        .iter()
        .find(|w| matches!(w.warning, CssParseWarnMsgInner::TooManyFontFeatures { .. }))
        .map(|w| w.warning.to_string())
        .unwrap();
    assert!(
        message.contains("font-feature-settings")
            && message.contains(&written.to_string())
            && message.contains(&MAX_FONT_FEATURES.to_string()),
        "{message}"
    );
    // the warning is no copy of the value
    assert!(message.len() < 200, "{} bytes", message.len());
}

/// Values within the cap, `normal`, or non-list values emit no feature-cap warnings.
#[test]
fn a_font_feature_list_within_the_cap_and_the_values_that_are_no_list_earn_no_warning() {
    for value in [
        features_text(MAX_FONT_FEATURES),
        features_text(1),
        "normal".to_string(),
        "inherit".to_string(),
        "\"liga\" 0, \"tnum\"".to_string(),
    ] {
        let source = format!("p {{ font-feature-settings: {value}; }}");
        let (_css, warnings) = new_from_str(&source);
        assert!(font_features_counts(&warnings).is_empty(), "{value}: {warnings:?}");
    }
}

/// Only `font-feature-settings` has this cap.
#[test]
fn another_property_with_a_long_value_earns_no_features_warning() {
    let source = format!(
        "p {{ font-variation-settings: {}; }}",
        axes_text(MAX_VARIATION_AXES + 6)
    );
    let (_css, warnings) = new_from_str(&source);
    assert!(font_features_counts(&warnings).is_empty(), "{warnings:?}");
}

/// The messages that say that a rule was left out because the rules multiply.
fn left_out(warnings: &[CssParseWarnMsg<'_>]) -> usize {
    structure_messages(warnings)
        .iter()
        .filter(|message| **message == TOO_MANY_RULES)
        .count()
}

/// 30 rules inside each other with two selectors each are 2^30 selectors, out of 150 letters.
///
/// Mutation: no room asked for in the pairs of a nested rule (gigabytes).
#[test]
fn rules_inside_each_other_do_not_multiply_without_end() {
    let hostile = format!(
        "{}{} a {{ width: 1px; }}",
        "p,p{".repeat(30),
        "}".repeat(30)
    );
    let (css, warnings) = new_from_str(&hostile);
    assert_eq!(
        left_out(&warnings),
        1,
        "one word for all of them: {warnings:?}"
    );
    assert_eq!(css.rules.len(), 1, "the rule behind them stands");
    // Three levels with ten selectors each, as somebody may write them.
    let ten = |name: &str| vec![name; 10].join(",");
    let honest = format!(
        "{}{{{}{{{}{{width:1px}}}}}}",
        ten(".a"),
        ten(".b"),
        ten(".c")
    );
    let (css, warnings) = new_from_str(&honest);
    assert_eq!((css.rules.len(), left_out(&warnings)), (1000, 0));
}

/// The copies that a selector list gets: of the declarations, of the conditions around the rule,
/// and of the selectors of the rule around an `@media`.
///
/// Mutation: any of the three taken without asking for room.
#[test]
fn the_copies_for_each_selector_are_counted() {
    let selectors = vec![".a"; 5_000].join(",");
    let variables: String = (0..5_000).map(|i| format!("--v{i}:1;")).collect();
    let declarations = format!("{selectors}{{{variables}}}");
    let conditions = format!(
        "{}{selectors}{{width:1px}}{}",
        "@media (min-width: 1px) {".repeat(1_000),
        "}".repeat(1_000)
    );
    let copied_lists = format!("{selectors}{{{}}}", "@media x{}".repeat(5_000));
    for (what, sheet) in [
        ("declarations", declarations),
        ("conditions", conditions),
        ("lists", copied_lists),
    ] {
        let (css, warnings) = new_from_str(&sheet);
        assert!(left_out(&warnings) > 0, "{what}: {} rules", css.rules.len());
    }
}

/// `--><!--` parts a sheet into pieces. They share one room.
///
/// Mutation: a new room for each piece.
#[test]
fn the_pieces_of_a_sheet_share_one_room() {
    // Each piece alone fits into the room that a short sheet has at least.
    let piece = format!(
        "{}{{{}{{width:1px}}}}<!--",
        vec!["p"; 20].join(","),
        vec!["a"; 20].join(",")
    );
    let (one, none) = new_from_str(&piece);
    assert_eq!((one.rules.len(), left_out(&none)), (400, 0));
    let sheet = piece.repeat(100);
    let (css, warnings) = new_from_str(&sheet);
    assert!(left_out(&warnings) > 0, "{} rules", css.rules.len());
}
