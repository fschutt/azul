//! The colour of the tab of a sheet.

use super::*;

const NS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";

fn sheet_with(first: &str) -> String {
    format!("<worksheet {NS}>{first}<dimension ref=\"A1\"/><sheetData/></worksheet>")
}

fn colored(color: Option<&str>) -> Layout {
    Layout { sheet: "Sheet1".into(), tab_color: Some(color.map(ToString::to_string)), ..Layout::default() }
}

fn apply_ok(xml: &str, layout: &Layout) -> String {
    let out = apply(xml, layout).expect("applies");
    roxmltree::Document::parse(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    out
}

#[test]
fn a_sheet_with_no_properties_gets_them_with_the_colour_as_its_first_element() {
    let xml = sheet_with("");
    let out = apply_ok(&xml, &colored(Some("#ff8800")));
    assert_eq!(out, format!("<worksheet {NS}><sheetPr><tabColor rgb=\"FFFF8800\"/></sheetPr><dimension ref=\"A1\"/><sheetData/></worksheet>"));
}

#[test]
fn a_colour_replaces_the_one_the_sheet_has_and_keeps_the_other_properties() {
    let xml = sheet_with("<sheetPr codeName=\"S1\"><tabColor theme=\"4\"/><pageSetUpPr fitToPage=\"1\"/></sheetPr>");
    let out = apply_ok(&xml, &colored(Some("#00FF00")));
    assert_eq!(out, sheet_with("<sheetPr codeName=\"S1\"><tabColor rgb=\"FF00FF00\"/><pageSetUpPr fitToPage=\"1\"/></sheetPr>"));
}

#[test]
fn a_sheet_properties_element_without_children_or_without_a_colour_takes_the_colour_first() {
    let out = apply_ok(&sheet_with("<sheetPr codeName=\"S1\"/>"), &colored(Some("#112233")));
    assert_eq!(out, sheet_with("<sheetPr codeName=\"S1\"><tabColor rgb=\"FF112233\"/></sheetPr>"));
    let out = apply_ok(&sheet_with("<sheetPr><outlinePr summaryBelow=\"0\"/></sheetPr>"), &colored(Some("#112233")));
    assert_eq!(out, sheet_with("<sheetPr><tabColor rgb=\"FF112233\"/><outlinePr summaryBelow=\"0\"/></sheetPr>"));
}

#[test]
fn no_colour_takes_the_one_the_sheet_has_away_and_leaves_a_sheet_without_one_as_it_is() {
    let out = apply_ok(&sheet_with("<sheetPr><tabColor rgb=\"FFFF0000\"/><outlinePr summaryBelow=\"0\"/></sheetPr>"), &colored(None));
    assert_eq!(out, sheet_with("<sheetPr><outlinePr summaryBelow=\"0\"/></sheetPr>"));
    let plain = sheet_with("");
    assert_eq!(apply_ok(&plain, &colored(None)), plain);
    let empty = sheet_with("<sheetPr/>");
    assert_eq!(apply_ok(&empty, &colored(None)), empty);
}

#[test]
fn a_colour_that_is_no_rgb_is_refused_and_a_layout_without_a_colour_does_not_touch_it() {
    assert!(apply(&sheet_with(""), &colored(Some("orange"))).is_err());
    let xml = sheet_with("<sheetPr><tabColor theme=\"4\"/></sheetPr>");
    assert_eq!(apply_ok(&xml, &Layout::default()), xml);
}

#[test]
fn a_colour_with_prefixed_names_uses_the_prefix() {
    let xml = "<x:worksheet xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:sheetData/></x:worksheet>";
    let out = apply_ok(xml, &colored(Some("#010203")));
    assert!(out.contains("<x:sheetPr><x:tabColor rgb=\"FF010203\"/></x:sheetPr>"), "{out}");
}
