//! The longest length the engine takes (`MAX_LENGTH_PX`): what is written past it is held at it, and so is what a percentage, an
//! `em` or a viewport unit makes of it; an axis with no size stays what it is; the style sheet is told once.
#![allow(clippy::float_cmp)] // the limit is an exact power of two

use super::*;
use crate::parser2::{new_from_str, CssParseWarnMsgInner};

const METRICS: [SizeMetric; 12] = [
    SizeMetric::Px,
    SizeMetric::Pt,
    SizeMetric::Em,
    SizeMetric::Rem,
    SizeMetric::In,
    SizeMetric::Cm,
    SizeMetric::Mm,
    SizeMetric::Percent,
    SizeMetric::Vw,
    SizeMetric::Vh,
    SizeMetric::Vmin,
    SizeMetric::Vmax,
];

/// The limit, and the f32 above it (4 px at this size): an inch and a centimetre are rounded on their way.
const WITHIN: f32 = MAX_LENGTH_PX + 4.0;

fn page() -> ResolutionContext {
    ResolutionContext {
        containing_block_size: PhysicalSize::new(400.0, 300.0),
        element_size: Some(PhysicalSize::new(100.0, 50.0)),
        viewport_size: PhysicalSize::new(400.0, 300.0),
        ..ResolutionContext::default()
    }
}

#[test]
fn the_limit_is_a_number_that_a_length_can_hold() {
    // 32 bits hold 2,147,483 px in thousandths: a limit past that end would be cut to it without a word
    let longest = if isize::BITS < 64 { 2_097_152.0 } else { 33_554_432.0 };
    assert_eq!(MAX_LENGTH_PX, longest);
    for sign in [1.0, -1.0] {
        let value = PixelValue::px(sign * f32::MAX);
        assert_eq!(value.number.get(), sign * MAX_LENGTH_PX);
        assert!(value.number.number().abs() < isize::MAX, "held by the limit, not by the end of the number");
    }
}

#[test]
fn no_unit_makes_a_length_past_the_limit() {
    for metric in METRICS {
        for number in [1e9_f32, 1e20, f32::MAX, f32::INFINITY] {
            for sign in [1.0_f32, -1.0] {
                let value = PixelValue::from_metric(metric, sign * number);
                let resolved = value.resolve_with_context(&page(), PropertyContext::Width);
                assert!(resolved.abs() <= WITHIN, "{number}{metric} is {resolved} px");
                assert_eq!(resolved.is_sign_negative(), sign < 0.0, "{number}{metric} keeps its sign");
                let legacy = value.to_pixels_internal(400.0, 16.0, 16.0);
                assert!(legacy.abs() <= WITHIN, "{number}{metric} is {legacy} px in the older resolver");
            }
        }
    }
}

#[test]
fn an_ordinary_length_is_untouched() {
    assert_eq!(PixelValue::percent(250.0).resolve_with_context(&page(), PropertyContext::Height), 750.0);
    assert_eq!(PixelValue::em(1.5).resolve_with_context(&page(), PropertyContext::Other), 24.0);
    assert_eq!(PixelValue::px(1_000_000.0).number.get(), 1_000_000.0);
}

#[test]
fn an_axis_with_no_size_is_no_length_and_is_not_cut() {
    // layout says "no size" with f32::MAX or infinity: what is resolved against it must not look like a size
    assert_eq!(NormalizedPercentage::new(1.0).resolve(f32::MAX), f32::MAX);
    assert_eq!(NormalizedPercentage::new(0.5).resolve(f32::INFINITY), f32::INFINITY);
    assert!(NormalizedPercentage::new(0.0).resolve(f32::INFINITY).is_nan());
}

#[test]
fn a_box_a_little_above_the_limit_is_a_size_like_any_other() {
    // a box held at the limit, with 10 px of padding: what is resolved against it is held at the box
    let padded = MAX_LENGTH_PX + 20.0;
    assert_eq!(NormalizedPercentage::new(335_544.3).resolve(padded), padded);
    assert_eq!(NormalizedPercentage::new(1.0).resolve(padded), padded, "all of it is all of it");
    // a list of 48 million px: a row as wide or tall as half of it is not cut at the limit of one length
    assert_eq!(NormalizedPercentage::new(1.0).resolve(48_000_000.0), 48_000_000.0);
    assert_eq!(capped_length_px(f32::MAX, 0.0), MAX_LENGTH_PX);
}

#[test]
fn a_line_is_no_taller_than_one_length() {
    use crate::props::style::StyleLineHeight;

    for line in [
        StyleLineHeight::Number(FloatValue::new(1e20)),
        StyleLineHeight::Percentage(crate::props::basic::PercentageValue::new(1e20)),
        StyleLineHeight::Length(PixelValue::from_metric(SizeMetric::Vh, 1e20)),
        StyleLineHeight::Length(PixelValue::em(1e20)),
    ] {
        let px = line.resolve_px(16.0, 16.0, 400.0, 300.0).expect("a height");
        assert!(px > 0.0 && px <= WITHIN, "{line:?} is {px} px");
    }
    let line = StyleLineHeight::Number(FloatValue::new(1.5));
    assert_eq!(line.resolve_px(16.0, 16.0, 400.0, 300.0), Some(24.0));
}

#[test]
fn a_length_past_the_limit_is_found_in_a_value() {
    for over in [
        "99999999999999999999%",
        "-1e20px",
        "0 0 40000000px red",
        "calc(100% - 9e9px)",
        "3e6in",
        "1E+12em",
    ] {
        assert!(writes_length_over_limit(over), "{over}");
    }
    for fine in [
        "100%",
        "2097152px",
        "12px solid #99999999999",
        "400000000",
        "1e3px",
        "2em",
        "url(a99999999999px.png)",
        "\u{665}px",
        "",
        "9",
        "9e",
        "9e+",
    ] {
        assert!(!writes_length_over_limit(fine), "{fine}");
    }
}

#[test]
fn a_style_sheet_with_such_lengths_is_told_once() {
    let source = "p { top: 99999999999999999999%; width: 9e30px; } div { height: 5e20px; color: red; }";
    let (_, warnings) = new_from_str(source);
    let said: Vec<String> = warnings
        .iter()
        .filter(|w| matches!(w.warning, CssParseWarnMsgInner::LengthOverLimit { .. }))
        .map(|w| w.warning.to_string())
        .collect();
    assert_eq!(said.len(), 1, "{warnings:?}");
    assert!(said[0].contains("top") && said[0].contains(&format!("held at {MAX_LENGTH_PX} px")), "{}", said[0]);
    assert!(new_from_str("p { top: 50%; width: 9000px; }").1.is_empty());
}

#[test]
fn the_message_does_not_repeat_a_value_of_any_length() {
    let source = format!("p {{ top: {}%; }}", "9".repeat(50_000));
    let (_, warnings) = new_from_str(&source);
    let message = warnings.first().expect("the length is past the limit").warning.to_string();
    assert!(message.len() < 300, "{} bytes", message.len());
}
