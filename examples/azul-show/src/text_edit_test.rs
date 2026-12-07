use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;
use crate::model::{Deck, LayoutKind, PlaceholderRole, SlideSize, Theme};

fn set(deck: &mut Deck, slide: usize, role: PlaceholderRole, text: &str) {
    let element = deck.slides[slide].elements.iter_mut().find(|e| e.placeholder == Some(role)).expect("a placeholder");
    element.body_mut().expect("a text body").set_text(text);
}

/// A deck of two slides: a title slide and a slide with a title and a body of two paragraphs.
fn deck() -> Deck {
    let mut deck = Deck::new("d", "Plans", Theme::office(), SlideSize::Wide);
    set(&mut deck, 0, PlaceholderRole::Title, "Quarterly plan");
    set(&mut deck, 0, PlaceholderRole::Subtitle, "Costs fell");
    let at = deck.add_slide(1, LayoutKind::TitleAndContent);
    set(&mut deck, at, PlaceholderRole::Title, "Agenda");
    set(&mut deck, at, PlaceholderRole::Body, "First item\nSecond item");
    deck
}

fn slide_xml(slide: &crate::model::Slide) -> String {
    let mut all = Vec::new();
    paragraphs(&slide.elements, &mut all);
    let mut xml = String::from("<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree><p:sp><p:txBody>");
    for paragraph in all {
        xml.push_str("<a:p>");
        for run in &paragraph.runs {
            xml.push_str(&format!("<a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r>", run.text));
        }
        xml.push_str("</a:p>");
    }
    xml.push_str("</p:txBody></p:sp></p:spTree></p:cSld></p:sld>");
    xml
}

/// The file the deck would have come from: a presentation with its slides and a part the app does not know.
fn file_of(deck: &Deck) -> Vec<u8> {
    let mut ids = String::new();
    let mut rels = String::new();
    let mut parts: Vec<(String, String)> = Vec::new();
    for (i, slide) in deck.slides.iter().enumerate() {
        let n = i + 1;
        ids.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{n}\"/>", 255 + n));
        rels.push_str(&format!("<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{n}.xml\"/>"));
        parts.push((format!("ppt/slides/slide{n}.xml"), slide_xml(slide)));
    }
    parts.push(("ppt/presentation.xml".into(), format!("<p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>")));
    parts.push(("ppt/_rels/presentation.xml.rels".into(), format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>")));
    parts.push(("ppt/slideMasters/slideMaster1.xml".into(), "<p:sldMaster/>".repeat(40)));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(file: &[u8], name: &str) -> String {
    String::from_utf8(azoffice::package::read_part(file, name, 1 << 20).unwrap()).unwrap()
}

fn first_run(deck: &mut Deck, slide: usize, role: PlaceholderRole) -> &mut crate::model::Run {
    let element = deck.slides[slide].elements.iter_mut().find(|e| e.placeholder == Some(role)).unwrap();
    &mut element.body_mut().unwrap().paragraphs[0].runs[0]
}

#[test]
fn a_changed_text_is_made_on_its_slide_and_nothing_else_of_the_file_changes() {
    let before = deck();
    let original = file_of(&before);
    let mut after = before.clone();
    first_run(&mut after, 0, PlaceholderRole::Title).text = "Quarterly plans".to_string();
    let saved = patched(&original, &before, &after).expect("a patch");
    assert!(part(&saved, "ppt/slides/slide1.xml").contains("<a:t>Quarterly plans</a:t>"));
    assert_eq!(part(&saved, "ppt/slides/slide2.xml"), part(&original, "ppt/slides/slide2.xml"));
    let cmp = azoffice::patch::compare(&original, &saved).unwrap();
    assert_eq!(cmp.changed, vec!["ppt/slides/slide1.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
}

#[test]
fn texts_on_two_slides_and_a_deck_that_has_not_changed() {
    let before = deck();
    let original = file_of(&before);
    assert_eq!(patched(&original, &before, &before).unwrap(), original, "no change is the file itself");
    let mut after = before.clone();
    first_run(&mut after, 0, PlaceholderRole::Subtitle).text = "Costs fell again".to_string();
    first_run(&mut after, 1, PlaceholderRole::Body).text = "First point".to_string();
    after.title = "Renamed".to_string();
    let saved = patched(&original, &before, &after).expect("a patch");
    assert!(part(&saved, "ppt/slides/slide1.xml").contains("<a:t>Costs fell again</a:t>"));
    assert!(part(&saved, "ppt/slides/slide2.xml").contains("<a:t>First point</a:t>") && part(&saved, "ppt/slides/slide2.xml").contains("<a:t>Second item</a:t>"));
}

#[test]
fn any_other_change_is_not_made_into_the_file() {
    let before = deck();
    let original = file_of(&before);
    // a moved shape
    let mut moved = before.clone();
    moved.slides[0].elements[0].frame.x += 10.0;
    assert!(patched(&original, &before, &moved).is_none());
    // a new slide
    let mut more = before.clone();
    more.add_slide(2, LayoutKind::Blank);
    assert!(patched(&original, &before, &more).is_none());
    // another note
    let mut noted = before.clone();
    noted.slides[0].notes.push('!');
    assert!(patched(&original, &before, &noted).is_none());
    // a paragraph more
    let mut longer = before.clone();
    set(&mut longer, 1, PlaceholderRole::Body, "First item\nSecond item\nThird item");
    assert!(patched(&original, &before, &longer).is_none());
    // a line break inside a run stands for something else in the file
    let mut broken = before.clone();
    first_run(&mut broken, 0, PlaceholderRole::Title).text = "Quarterly\nplan".to_string();
    assert!(patched(&original, &before, &broken).is_none());
}

#[test]
fn a_text_that_two_paragraphs_share_is_never_patched() {
    let mut before = deck();
    set(&mut before, 1, PlaceholderRole::Body, "Same\nSame");
    let original = file_of(&before);
    let mut after = before.clone();
    after.slides[1].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).unwrap().body_mut().unwrap().paragraphs[1].runs[0].text = "Other".to_string();
    assert!(patched(&original, &before, &after).is_none(), "the app could not tell which one of the two changed");
}

#[test]
fn a_file_with_another_number_of_slides_than_the_deck_is_left_alone() {
    let before = deck();
    let mut one_slide = before.clone();
    one_slide.slides.pop();
    let original = file_of(&one_slide);
    let mut after = before.clone();
    first_run(&mut after, 0, PlaceholderRole::Title).text = "Quarterly plans".to_string();
    assert!(patched(&original, &before, &after).is_none());
}
