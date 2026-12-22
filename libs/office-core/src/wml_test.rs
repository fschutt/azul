use super::*;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn shown(xml: &str) -> String {
    Para::parse(xml).expect("a paragraph").whole().text.into_iter().collect()
}

#[test]
fn the_shown_text_is_what_the_reader_shows() {
    let p = format!(
        r#"<w:p {NS}><w:pPr/><w:r><w:t>a</w:t><w:tab/><w:t>b&#233;</w:t><w:br/></w:r><w:ins w:id="1"><w:r><w:t>in</w:t></w:r></w:ins><w:del w:id="2"><w:r><w:delText>out</w:delText></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r><w:r><w:rPr><w:vanish w:val="0"/></w:rPr><w:t>!</w:t></w:r><w:r><w:instrText>CODE</w:instrText></w:r></w:p>"#
    );
    assert_eq!(shown(&p), "a\tb\u{e9}\nin!");
}

#[test]
fn a_flow_is_its_paragraphs_and_tables_and_nothing_in_them() {
    let xml = "<w:body><w:p><w:r><w:pict><w:txbxContent><w:p/></w:txbxContent></w:pict></w:r></w:p><w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr/></w:body>";
    let f = flow(xml, "body").expect("a flow");
    assert_eq!(f.units.iter().map(|u| u.table).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(f.prefix, "w:");
    assert!(flow("<w:body><w:p></w:body>", "body").is_err());
    assert!(flow("<w:body><w:p>", "body").is_err());
    assert_eq!(flow("<x/>", "body").err(), Some(Unpatchable::NoMain));
}

#[test]
fn ids_that_may_be_there_once_are_not_copied() {
    assert_eq!(without_ids(r#"<w:p w14:paraId="1A" w:rsidR="2" w14:textId='3'>"#), r#"<w:p w:rsidR="2">"#);
    assert_eq!(without_ids("<w:p>"), "<w:p>");
    assert_eq!(without_ids(r#"<w:p w:x="paraId">"#), r#"<w:p w:x="paraId">"#);
}

#[test]
fn fields_are_whole_or_in_parts() {
    let ch = |t: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{t}"/></w:r>"#);
    let p = format!("<w:p>{}{}{}{}{}</w:p>", ch("end"), ch("begin"), ch("begin"), ch("end"), ch("end"));
    let para = Para::parse(&p).expect("a paragraph");
    assert_eq!(para.fields(), (vec![(2, 3), (1, 4)], vec![0]));
    assert_eq!(para.field_balance(), -1);
}

#[test]
fn wrappers_without_an_end_and_nested_too_deep_are_refused() {
    let deep = format!("<w:p>{}{}</w:p>", "<w:smartTag><w:r/>".repeat(60), "</w:smartTag>".repeat(60));
    assert!(Para::parse(&deep).is_err());
    assert!(Para::parse("<w:p><w:r></w:p>").is_err());
    assert!(Para::parse("").is_err());
}
