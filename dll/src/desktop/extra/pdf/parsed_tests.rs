//! Tests for `ParsedPdf` (page counts, page sizes, SVG rendering, text extraction, and outlines)
//! using synthetic `printpdf` documents (no system fonts or layout required).

use printpdf::{
    BuiltinFont, Mm, Op, PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, TextItem,
};

use super::{ParsedPdf, PdfPageSize};

/// A4 portrait in points (210 mm x 297 mm).
const A4_W_PT: f32 = 595.2756;
const A4_H_PT: f32 = 841.8898;

fn text_page(width: Mm, height: Mm, text: &str) -> PdfPage {
    let ops = vec![
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(20.0), Mm(270.0)),
        },
        Op::SetFont {
            font: PdfFontHandle::Builtin(BuiltinFont::Helvetica),
            size: Pt(12.0),
        },
        Op::ShowText {
            items: vec![TextItem::Text(text.to_string())],
        },
        Op::EndTextSection,
    ];
    PdfPage::new(width, height, ops)
}

fn save(doc: &PdfDocument) -> Vec<u8> {
    doc.save(&PdfSaveOptions::default(), &mut Vec::new())
}

/// Page 1: A4 portrait with "Hello page one"; page 2: A4 landscape, empty.
fn two_pages() -> Vec<u8> {
    let mut doc = PdfDocument::new("PDF9 sample");
    doc.pages
        .push(text_page(Mm(210.0), Mm(297.0), "Hello page one"));
    doc.pages
        .push(PdfPage::new(Mm(297.0), Mm(210.0), Vec::new()));
    save(&doc)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.1
}

#[test]
fn a_parsed_pdf_reports_its_page_count_and_page_sizes_in_points() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    assert!(pdf.is_valid(), "error: {}", pdf.get_error().as_str());
    assert_eq!(pdf.page_count(), 2);

    let first = pdf.page_size(0);
    assert!(
        close(first.width_pt, A4_W_PT) && close(first.height_pt, A4_H_PT),
        "page 1 must be A4 portrait in points, got {first:?}"
    );
    let second = pdf.page_size(1);
    assert!(
        close(second.width_pt, A4_H_PT) && close(second.height_pt, A4_W_PT),
        "page 2 must be A4 landscape in points, got {second:?}"
    );
}

#[test]
fn page_n_renders_as_a_standalone_svg_the_size_of_the_page() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    let svg = pdf
        .page_to_svg(0)
        .into_option()
        .expect("page 1 must render to SVG");
    let svg = svg.as_str();
    assert!(
        svg.starts_with("<svg"),
        "not a standalone SVG: {}",
        &svg[..svg.len().min(80)]
    );
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(
        svg.contains("viewBox=\"0 0 595.2"),
        "the SVG's user space must be the page's points: {}",
        &svg[..svg.len().min(200)]
    );
    assert!(
        svg.contains("Hello page one"),
        "page 1's text must be in its SVG"
    );

    let landscape = pdf
        .page_to_svg(1)
        .into_option()
        .expect("page 2 must render");
    assert!(landscape.as_str().contains("viewBox=\"0 0 841.8"));
}

#[test]
fn a_page_past_the_end_has_no_svg_no_text_and_a_zero_size() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    assert!(pdf.page_to_svg(2).is_none());
    assert!(pdf.page_to_svg(usize::MAX).is_none());
    assert_eq!(pdf.page_size(2), PdfPageSize::default());
    assert!(pdf.page_text(2).as_slice().is_empty());
}

#[test]
fn the_text_of_a_page_is_extracted_for_search() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    let text: Vec<String> = pdf
        .page_text(0)
        .as_slice()
        .iter()
        .map(|s| s.as_str().to_string())
        .collect();
    assert!(
        text.join(" ").contains("Hello page one"),
        "page 1's text runs: {text:?}"
    );
    assert!(pdf.page_text(1).as_slice().is_empty(), "page 2 has no text");
}

#[test]
fn the_document_title_comes_from_the_info_dictionary() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    assert_eq!(pdf.get_title().as_str(), "PDF9 sample");
}

#[test]
fn bytes_that_are_not_a_pdf_give_an_invalid_handle_with_an_error_and_no_pages() {
    let pdf = ParsedPdf::create_from_bytes(b"this is not a PDF");
    assert!(!pdf.is_valid());
    assert!(
        !pdf.get_error().as_str().is_empty(),
        "the parse error must be reported"
    );
    assert_eq!(pdf.page_count(), 0);
    assert!(pdf.page_to_svg(0).is_none());

    let empty = ParsedPdf::create_from_bytes(&[]);
    assert!(!empty.is_valid());
    assert_eq!(empty.page_count(), 0);
}

#[test]
fn a_default_handle_is_empty_and_safe_to_query() {
    let pdf = ParsedPdf::default();
    assert!(!pdf.is_valid());
    assert_eq!(pdf.page_count(), 0);
    assert_eq!(pdf.page_size(0), PdfPageSize::default());
    assert!(pdf.page_to_svg(0).is_none());
    assert_eq!(pdf.outline_count(), 0);
    let copy = pdf.clone();
    assert_eq!(copy.page_count(), 0);
}

#[test]
fn clones_share_one_parse_and_outlive_the_original() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    let copy = pdf.clone();
    assert_eq!(
        pdf.ptr, copy.ptr,
        "a clone shares the parse, it does not re-parse"
    );
    drop(pdf);
    assert_eq!(copy.page_count(), 2);
    assert!(copy.page_to_svg(0).is_some());
}

#[test]
fn a_parsed_pdf_can_be_read_from_another_thread() {
    let pdf = ParsedPdf::create_from_bytes(&two_pages());
    let copy = pdf.clone();
    let count = std::thread::spawn(move || {
        let svg = copy.page_to_svg(1).into_option().map(|s| s.as_str().len());
        (copy.page_count(), svg)
    })
    .join()
    .expect("the worker must not panic");
    assert_eq!(count.0, 2);
    assert!(count.1.is_some_and(|len| len > 0));
}

#[test]
fn the_outline_lists_the_bookmarks_in_document_order_with_zero_based_pages() {
    let mut doc = PdfDocument::new("outline");
    for i in 0..12 {
        doc.pages
            .push(text_page(Mm(210.0), Mm(297.0), &format!("Body {}", i + 1)));
    }
    // printpdf's bookmark pages are 1-based; twelve entries, so a sort by the
    // entries' string ids ("bookmark_10" < "bookmark_2") would scramble them.
    for i in 0..12 {
        doc.add_bookmark(&format!("Section {:02}", i + 1), i + 1);
    }
    let pdf = ParsedPdf::create_from_bytes(&save(&doc));
    assert!(pdf.is_valid(), "error: {}", pdf.get_error().as_str());
    assert_eq!(pdf.outline_count(), 12);
    for i in 0..12 {
        assert_eq!(
            pdf.outline_title(i).as_str(),
            format!("Section {:02}", i + 1),
            "entry {i} out of order"
        );
        assert_eq!(
            pdf.outline_page(i),
            i,
            "entry {i} must jump to page index {i}"
        );
    }
    assert_eq!(pdf.outline_title(12).as_str(), "");
}

#[test]
fn the_legacy_all_pages_call_and_the_handle_render_the_same_svg() {
    let bytes = two_pages();
    let all = super::pdf_to_svg_pages(&bytes);
    let pdf = ParsedPdf::create_from_bytes(&bytes);
    assert_eq!(all.len(), pdf.page_count());
    for (i, svg) in all.iter().enumerate() {
        let one = pdf.page_to_svg(i).into_option().expect("each page renders");
        assert_eq!(
            svg.as_str(),
            one.as_str(),
            "page {i}: one render path, not two"
        );
    }
}

/// Page using the embedded `azul-mock-prop` font ("Mi" at 100 pt, 20 mm from the left).
fn embedded_font_pdf() -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../layout/tests/fonts/azul-mock-prop.ttf");
    let bytes = std::fs::read(path).expect("the test font");
    let font =
        printpdf::ParsedFont::from_bytes(&bytes, 0, &mut Vec::new()).expect("the font parses");
    let mut doc = PdfDocument::new("embedded");
    let id = doc.add_font(&font);
    let ops = vec![
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(20.0), Mm(200.0)),
        },
        Op::SetFont {
            font: PdfFontHandle::External(id),
            size: Pt(100.0),
        },
        Op::ShowText {
            items: vec![TextItem::Text("Mi".to_string())],
        },
        Op::EndTextSection,
    ];
    doc.pages.push(PdfPage::new(Mm(210.0), Mm(297.0), ops));
    save(&doc)
}

/// Verifies the PDF -> SVG -> XML -> DOM pipeline preserves selectable text rendered in the PDF's embedded font.
#[test]
fn a_page_is_a_dom_whose_text_is_text_in_the_pages_own_font() {
    use azul_core::{
        dom::{Dom, DomId, NodeType},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use azul_layout::{
        callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
        window::LayoutWindow, window_state::FullWindowState,
    };

    let pdf = ParsedPdf::create_from_bytes(&embedded_font_pdf());
    assert!(pdf.is_valid(), "error: {}", pdf.get_error().as_str());
    let svg = pdf.page_to_svg(0).into_option().expect("an SVG of page 1");
    let svg = svg.as_str();
    assert!(svg.contains("@font-face"), "the page embeds its font: {}", &svg[..svg.len().min(400)]);

    let xml = azul_layout::xml::parse_xml(svg).expect("the page's SVG is XML");
    let page = azul_layout::xml::dom_fragment_from_parsed_xml(xml);
    assert!(
        matches!(page.root.get_node_type(), NodeType::Svg),
        "the fragment is the <svg>, not a document: {:?}",
        page.root.get_node_type()
    );
    fn texts(dom: &Dom, out: &mut String) {
        if let NodeType::Text(text) = dom.root.get_node_type() {
            out.push_str(text.as_str());
        }
        for child in dom.children.as_ref() {
            texts(child, out);
        }
    }
    let mut text = String::new();
    texts(&page, &mut text);
    assert!(text.contains("Mi"), "the page's characters are in the DOM: {text:?}");

    // The page at 1 px per pt (the SVG's own size).
    let mut body = Dom::create_body().with_css("margin: 0px").with_child(page);
    let styled = StyledDom::create(&mut body, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(800.0, 900.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .unwrap();
    let dl = &lw.get_layout_result(&DomId::ROOT_ID).unwrap().display_list;
    let xs: Vec<f32> = dl
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => Some(glyphs.iter().map(|g| g.point.x)),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(xs.len(), 2, "the two characters are drawn: {xs:?}");
    // 20 mm = 56.7 pt from the left; M is 0.9 em of 100 pt.
    assert!((xs[0] - 56.69).abs() < 1.0, "the text starts where the PDF puts it: {xs:?}");
    assert!(
        (xs[1] - xs[0] - 90.0).abs() < 1.0,
        "in the page's own font (M is 90 pt wide), not a system font: {xs:?}"
    );
}

/// A one-page Letter PDF (612 x 792 pt) with a form: a text field `name`
/// (value "Grace", 12 pt, at x 72..272, y 700..720 from the bottom) and a
/// check box `agree` (unchecked, x 72..84, y 650..662).
fn form_pdf() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] /DA (/Helv 0 Tf 0 g) >> >>"
            .to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R 5 0 R] >>".to_string(),
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /T (name) /FT /Tx /DA (/Helv 12 Tf 0 g) \
         /V (Grace) /Rect [72 700 272 720] >>"
            .to_string(),
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /T (agree) /FT /Btn /V /Off /AS /Off \
         /Rect [72 650 84 662] >>"
            .to_string(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn field_named(pdf: &ParsedPdf, name: &str) -> azul_core::pdf_form::PdfFormField {
    pdf.form_fields()
        .as_ref()
        .iter()
        .find(|f| f.name.as_str() == name)
        .cloned()
        .unwrap_or_else(|| panic!("no field {name}"))
}

#[test]
fn a_forms_fields_are_read_with_rects_from_the_pages_top_left() {
    use azul_core::pdf_form::PdfFormFieldKind;

    let pdf = ParsedPdf::create_from_bytes(&form_pdf());
    assert!(pdf.is_valid(), "error: {}", pdf.get_error().as_str());
    assert_eq!(pdf.form_fields().len(), 2);
    let name = field_named(&pdf, "name");
    assert_eq!(name.kind, PdfFormFieldKind::Text);
    assert_eq!(name.value.as_str(), "Grace");
    assert_eq!(name.font_size_pt, 12.0);
    let widget = &name.widgets.as_ref()[0];
    assert_eq!(widget.page, 0);
    assert!(
        close(widget.rect.x, 72.0)
            && close(widget.rect.y, 72.0)
            && close(widget.rect.width, 200.0)
            && close(widget.rect.height, 20.0),
        "792 - 720 = 72 from the top: {:?}",
        widget.rect
    );
    assert_eq!(field_named(&pdf, "agree").kind, PdfFormFieldKind::CheckBox);
    assert!(ParsedPdf::create_from_bytes(&two_pages()).form_fields().is_empty());
}

#[test]
fn a_page_renders_with_or_without_its_forms_values() {
    use azul_core::pdf_form::PdfPageSvgOptions;

    let pdf = ParsedPdf::create_from_bytes(&form_pdf());
    let with = pdf
        .page_to_svg_with(0, PdfPageSvgOptions { include_form_fields: true })
        .into_option()
        .expect("an SVG");
    assert!(with.as_str().contains(">Grace</text>"), "{}", with.as_str());
    let without = pdf
        .page_to_svg_with(0, PdfPageSvgOptions { include_form_fields: false })
        .into_option()
        .expect("an SVG");
    assert!(!without.as_str().contains("Grace"), "{}", without.as_str());
}

#[test]
fn a_filled_form_keeps_its_values_and_a_flattened_one_draws_them() {
    use azul_core::pdf_form::{PdfFieldValue, PdfPageSvgOptions, PdfRect, PdfStamp};
    use azul_layout::callbacks::ResultU8VecString;

    let pdf = ParsedPdf::create_from_bytes(&form_pdf());
    let values = vec![
        PdfFieldValue::create("name".into(), "Ada".into()),
        PdfFieldValue::create("agree".into(), "true".into()),
    ];
    let ResultU8VecString::Ok(filled) = pdf.fill_form(values.clone().into(), Vec::new().into(), false)
    else {
        panic!("the form fills");
    };
    let filled = ParsedPdf::create_from_bytes(filled.as_ref());
    assert!(filled.is_valid(), "{}", filled.get_error().as_str());
    assert_eq!(field_named(&filled, "name").value.as_str(), "Ada");
    assert_eq!(field_named(&filled, "agree").value.as_str(), "Yes");

    // Flattened, with a signature stamped under the field.
    let signature = r##"<svg viewBox="0 0 200 50"><path d="M10 40 C 60 0, 140 0, 190 40" stroke="#1a237e" stroke-width="4" fill="none"/></svg>"##;
    let stamp = PdfStamp::create(
        0,
        PdfRect { x: 72.0, y: 100.0, width: 200.0, height: 50.0 },
        signature.into(),
    );
    let ResultU8VecString::Ok(flat) = pdf.fill_form(values.into(), vec![stamp].into(), true) else {
        panic!("the form flattens");
    };
    let flat = ParsedPdf::create_from_bytes(flat.as_ref());
    assert!(flat.is_valid(), "{}", flat.get_error().as_str());
    assert!(flat.form_fields().is_empty(), "no form left");
    let svg = flat
        .page_to_svg_with(0, PdfPageSvgOptions::default())
        .into_option()
        .expect("an SVG");
    assert!(svg.as_str().contains("rgb(26, 35, 126)"), "the signature's stroke is on the page: {}", svg.as_str());
}

/// The warnings are what the parser skipped or guessed: its progress notes (severity Info, such as "Found font data") are not in them.
#[test]
fn the_warnings_of_a_document_hold_no_progress_note() {
    let parsed = ParsedPdf::create_from_bytes(&two_pages());
    assert!(parsed.is_valid());
    let lines = parsed.get_warnings();
    for line in lines.as_slice() {
        assert!(!line.as_str().starts_with("Info "), "a progress note counted as a warning: {}", line.as_str());
    }
}
