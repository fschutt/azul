use super::*;

const STYLES: &str = "<?xml version=\"1.0\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<numFmts count=\"1\"><numFmt numFmtId=\"164\" formatCode=\"0.0\"/></numFmts>\
<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
<cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
<xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"><alignment horizontal=\"center\"/></xf></cellXfs>\
</styleSheet>";

fn bold() -> Look {
    Look { bold: Some(true), ..Look::default() }
}

fn well_formed(xml: &str) {
    roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
}

fn xf(xml: &str, index: usize) -> String {
    let doc = roxmltree::Document::parse(xml).unwrap();
    let list = doc.descendants().find(|n| n.has_tag_name("cellXfs")).unwrap();
    let node = list.children().filter(roxmltree::Node::is_element).nth(index).unwrap_or_else(|| panic!("no format {index} in {xml}"));
    xml[node.range()].to_string()
}

#[test]
fn a_bold_cell_gets_the_bold_font_the_file_already_has_and_a_new_cell_format() {
    let mut book = StyleBook::open(STYLES).unwrap();
    let index = book.style_for(None, &bold()).unwrap();
    assert_eq!(index, 2, "after the two formats of the file");
    let xml = book.finish().expect("a change");
    well_formed(&xml);
    assert!(xml.contains("<fonts count=\"2\">"), "the same font is not added twice: {xml}");
    assert!(xml.contains("<cellXfs count=\"3\">"), "{xml}");
    assert!(xf(&xml, 2).contains("fontId=\"1\"") && xf(&xml, 2).contains("applyFont=\"1\""), "{}", xf(&xml, 2));
    // the formats of the file are as they were
    assert_eq!(xf(&xml, 0), xf(STYLES, 0));
    assert_eq!(xf(&xml, 1), xf(STYLES, 1));
}

#[test]
fn a_look_keeps_what_the_old_format_has_that_the_look_does_not_change() {
    let mut book = StyleBook::open(STYLES).unwrap();
    // format 1 has the number format 0.0 and a centered alignment
    let look = Look { font_size: Some(14), font_color: Some(Some("#ff0000".into())), fill: Some(Some("#FFFF00".into())), h_align: Some("right".into()), wrap: Some(true), ..Look::default() };
    let index = book.style_for(Some(1), &look).unwrap();
    let xml = book.finish().unwrap();
    well_formed(&xml);
    let made = xf(&xml, index as usize);
    assert!(made.contains("numFmtId=\"164\""), "{made}");
    assert!(made.contains("horizontal=\"right\"") && made.contains("wrapText=\"1\""), "{made}");
    assert!(made.contains("applyAlignment=\"1\"") && made.contains("applyFill=\"1\""), "{made}");
    assert!(xml.contains("<font><sz val=\"14\"/><color rgb=\"FFFF0000\"/><name val=\"Calibri\"/></font>"), "the children of a font are in Excel's order: {xml}");
    assert!(xml.contains("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFFFFF00\"/>"), "{xml}");
    assert!(xml.contains("<fonts count=\"3\">") && xml.contains("<fills count=\"3\">"), "{xml}");
}

#[test]
fn number_formats_are_built_in_the_files_or_new() {
    let mut book = StyleBook::open(STYLES).unwrap();
    let percent = book.style_for(None, &Look { num_fmt: Some("0%".into()), ..Look::default() }).unwrap();
    let same = book.style_for(None, &Look { num_fmt: Some("0.0".into()), ..Look::default() }).unwrap();
    let new = book.style_for(None, &Look { num_fmt: Some("0.000".into()), ..Look::default() }).unwrap();
    let general = book.style_for(Some(1), &Look { num_fmt: Some("General".into()), ..Look::default() }).unwrap();
    let xml = book.finish().unwrap();
    well_formed(&xml);
    assert!(xf(&xml, percent as usize).contains("numFmtId=\"9\""));
    assert!(xf(&xml, same as usize).contains("numFmtId=\"164\""), "a format the file has keeps its number");
    assert!(xf(&xml, new as usize).contains("numFmtId=\"165\""));
    assert!(xf(&xml, general as usize).contains("numFmtId=\"0\""));
    assert!(xml.contains("<numFmts count=\"2\">") && xml.contains("<numFmt numFmtId=\"165\" formatCode=\"0.000\"/>"), "{xml}");
}

#[test]
fn a_style_sheet_without_number_formats_gets_the_collection_before_the_fonts() {
    let plain = STYLES.replace("<numFmts count=\"1\"><numFmt numFmtId=\"164\" formatCode=\"0.0\"/></numFmts>", "");
    let mut book = StyleBook::open(&plain).unwrap();
    book.style_for(None, &Look { num_fmt: Some("0.000".into()), ..Look::default() }).unwrap();
    let xml = book.finish().unwrap();
    well_formed(&xml);
    let (formats, fonts) = (xml.find("<numFmts").expect("numFmts"), xml.find("<fonts").unwrap());
    assert!(formats < fonts, "{xml}");
    assert!(xml.contains("numFmtId=\"164\" formatCode=\"0.000\""), "the first custom number is 164: {xml}");
}

#[test]
fn the_same_look_twice_is_one_format_and_a_look_of_nothing_is_none() {
    let mut book = StyleBook::open(STYLES).unwrap();
    assert_eq!(book.style_for(Some(1), &Look::default()).unwrap(), 1);
    assert!(book.finish().is_none(), "nothing was added");
    let a = book.style_for(None, &bold()).unwrap();
    let b = book.style_for(None, &bold()).unwrap();
    assert_eq!(a, b);
    assert!(book.finish().unwrap().contains("<cellXfs count=\"3\">"));
}

#[test]
fn a_style_sheet_the_reader_does_not_know_is_refused_not_guessed() {
    assert!(StyleBook::open("<styleSheet/>").is_err());
    let mut book = StyleBook::open(STYLES).unwrap();
    assert!(book.style_for(Some(9), &bold()).is_err(), "a format the file does not have");
    assert!(book.style_for(None, &Look { fill: Some(Some("red".into())), ..Look::default() }).is_err(), "a color that is no #RRGGBB");
}
