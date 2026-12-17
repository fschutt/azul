//! Reading Markdown files: what Marp, reveal.js, Slidev and Pandoc write, the file this app
//! writes, and files that are too big or hostile.

use super::*;
use crate::{
    limits::{
        MAX_DIV_DEPTH, MAX_FRAME, MAX_LIST_LEVEL, MAX_MARKDOWN_BYTES, MAX_NOTES_CHARS, MAX_OUTLINE_CHARS, MAX_SLIDES,
        MAX_SLIDE_PARTS, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS, MAX_TITLE_CHARS,
    },
    model::{
        AnimationEffect, Background, ChartKind, Color, Element, ElementKind, Frame, ImageFit, ObjectKind, Slide, SlideSize,
        Theme, TransitionKind,
    },
    structure::{outline, parts, Part},
};

fn options() -> ImportOptions {
    ImportOptions {
        id: String::from("d"),
        theme: Theme::office(),
        default_title: String::from("Untitled"),
    }
}

fn read(text: &str) -> Import {
    import(text, &options())
}

/// One line per slide: the layout, then the outline of its parts, then the rest.
fn describe(deck: &Deck) -> Vec<String> {
    let mut out = Vec::new();
    for slide in &deck.slides {
        let mut line = format!("{:?}", slide.layout);
        for part in outline(slide) {
            line.push_str(" | ");
            line.push_str(&part);
        }
        if !slide.notes.is_empty() {
            line.push_str(&format!(" | notes {:?}", slide.notes));
        }
        out.push(line);
    }
    out
}

fn only_slide(import: &Import) -> &Slide {
    assert_eq!(import.deck.slides.len(), 1, "{:?}", describe(&import.deck));
    &import.deck.slides[0]
}

// ==== Marp ====

#[test]
fn marp_front_matter_directives_and_notes_are_read() {
    let text = "---\nmarp: true\ntheme: gaia\nsize: 4:3\npaginate: true\n---\n\n<!-- _class: lead -->\n# Marp deck\n\nBy me\n\n---\n\n<!-- backgroundColor: #123456 -->\n\n## Slide two\n\n- a\n- b\n\n<!-- speaker note one -->\n\n---\n\n# Third\n\n![w:200](x.png)\n";
    let got = read(text);
    assert_eq!(got.deck.size, SlideSize::Standard);
    assert_eq!(got.deck.title, "Marp deck");
    assert_eq!(got.template.as_deref(), Some("gaia"));
    assert_eq!(
        describe(&got.deck),
        [
            "TitleSlide | title: Marp deck | subtitle: By me",
            "TitleAndContent | title: Slide two | body (bullet 0): a | body (bullet 0): b | notes \"speaker note one\"",
            "TitleAndContent | title: Third | object image after Body 0",
        ]
    );
    assert_eq!(got.deck.slides[1].background, Some(Background::Solid { color: Color::rgb(0x12, 0x34, 0x56) }));
    assert_eq!(got.media, ["x.png"]);
    assert_eq!(got.report.diagnostics, [Diag::DirectiveIgnored(1)], "a class has no place on a slide");
}

#[test]
fn marp_backgrounds_are_a_picture_behind_the_slide_or_a_side_of_it() {
    let text = "# Full\n\n![bg](media/full.jpg)\n\n---\n\n# Fit\n\n![bg fit](media/fit.jpg)\n\n---\n\n# Right\n\ntext\n\n![bg right](media/side.png)\n\n---\n\n# Left\n\n![bg left fit](media/l.png)\n\ntext\n";
    let got = read(text);
    let s = &got.deck.slides;
    assert_eq!(s[0].background_image.as_ref().map(|b| (b.media.as_str(), b.fit)), Some(("media/full.jpg", ImageFit::Cover)));
    assert_eq!(s[1].background_image.as_ref().map(|b| (b.media.as_str(), b.fit)), Some(("media/fit.jpg", ImageFit::Contain)));
    assert!(s[2].background_image.is_none() && s[3].background_image.is_none(), "a side picture is an object");
    assert_eq!(s[2].layout, LayoutKind::TwoContent);
    assert_eq!(s[3].layout, LayoutKind::TwoContent);
    let right = outline(&s[2]);
    assert_eq!(right, ["title: Right", "body: text", "object image after Body2 0"]);
    let left = outline(&s[3]);
    assert_eq!(left, ["title: Left", "object image after Body 0", "body2: text"]);
    assert_eq!(got.media, ["media/full.jpg", "media/fit.jpg", "media/side.png", "media/l.png"]);
    assert_eq!(got.report.diagnostics, []);
}

#[test]
fn marps_heading_divider_makes_a_slide_of_each_heading_of_that_level() {
    let text = "---\nmarp: true\nheadingDivider: 2\n---\n\n# Deck\n\nintro\n\n## One\n\n- a\n\n## Two\n\n- b\n";
    let got = read(text);
    assert_eq!(
        describe(&got.deck),
        [
            "TitleSlide | title: Deck | subtitle: intro",
            "TitleAndContent | title: One | body (bullet 0): a",
            "TitleAndContent | title: Two | body (bullet 0): b",
        ]
    );
}

// ==== reveal.js ====

#[test]
fn revealjs_notes_run_to_the_end_of_the_slide_and_slide_comments_set_the_background() {
    let text = "# reveal deck\n\n---\n\n## Vertical\n\nText\n\nNote: say hi\nand more\n\n---\n\n<!-- .slide: data-background=\"#ff0000\" data-transition=\"fade\" -->\n## Red\n\n- one\n  - two\n\nNotes:\nsecond\n";
    let got = read(text);
    assert_eq!(
        describe(&got.deck),
        [
            "TitleOnly | title: reveal deck",
            "TitleAndContent | title: Vertical | body: Text | notes \"say hi\\nand more\"",
            "TitleAndContent | title: Red | body (bullet 0): one | body (bullet 1): two | notes \"second\"",
        ]
    );
    assert_eq!(got.deck.slides[2].background, Some(Background::Solid { color: Color::rgb(255, 0, 0) }));
    assert_eq!(got.deck.slides[2].transition.kind, TransitionKind::Fade);
    assert_eq!(got.report.diagnostics, []);
}

#[test]
fn revealjs_element_comments_and_background_pictures() {
    let text = "## A\n\n- x <!-- .element: class=\"fragment\" -->\n\n---\n\n<!-- .slide: data-background=\"media/bg.png\" -->\n## B\n";
    let got = read(text);
    assert_eq!(outline(&got.deck.slides[0]), ["title: A", "body (bullet 0): x"]);
    assert_eq!(got.deck.slides[1].background_image.as_ref().map(|b| b.media.as_str()), Some("media/bg.png"));
    assert_eq!(got.media, ["media/bg.png"]);
}

// ==== Slidev ====

#[test]
fn slidev_headmatter_per_slide_yaml_and_the_second_column_are_read() {
    let text = "---\ntheme: seriph\ntitle: Welcome\nlayout: cover\n---\n\n# Welcome\n\nsub\n\n---\nlayout: two-cols\ntransition: slide-left\n---\n\n# Cols\n\nleft\n\n::right::\n\nright\n\n<!--\nThe note\n-->\n\n---\nlayout: section\n---\n\n# Part 2\n";
    let got = read(text);
    assert_eq!(got.deck.title, "Welcome");
    assert_eq!(
        describe(&got.deck),
        [
            "TitleSlide | title: Welcome | subtitle: sub",
            "TwoContent | title: Cols | body: left | body2: right | notes \"The note\"",
            "SectionHeader | title: Part 2",
        ]
    );
    assert_eq!(got.deck.slides[1].transition.kind, TransitionKind::Push);
    assert_eq!(got.report.diagnostics, []);
}

#[test]
fn slidev_backgrounds_and_unknown_layouts() {
    let text = "---\nlayout: image-right\nbackground: media/x.png\n---\n\n# Img\n\n- a\n\n---\nbackground: \"#102030\"\n---\n\n# Second\n";
    let got = read(text);
    let first = &got.deck.slides[0];
    assert_eq!(first.background_image.as_ref().map(|b| b.media.as_str()), Some("media/x.png"));
    assert_eq!(first.layout, LayoutKind::TitleAndContent, "a layout this app does not have is inferred");
    assert_eq!(got.deck.slides[1].background, Some(Background::Solid { color: Color::rgb(0x10, 0x20, 0x30) }));
    assert!(got.deck.slides[1].background_image.is_none());
}

#[test]
fn headmatter_gives_every_slide_a_default_and_a_slide_of_its_own_wins() {
    let text = "---\nbackgroundColor: #202020\ntransition: slide-left\nlayout: cover\n---\n\n# One\n\nsub\n\n---\n\n# Two\n\n- a\n\n---\ntransition: none\n---\n\n# Three\n\n- b\n";
    let got = read(text);
    let s = &got.deck.slides;
    assert_eq!(s.len(), 3);
    assert!(s.iter().all(|s| s.background == Some(Background::Solid { color: Color::rgb(0x20, 0x20, 0x20) })));
    assert_eq!(s[0].transition.kind, TransitionKind::Push);
    assert_eq!(s[1].transition.kind, TransitionKind::Push);
    assert_eq!(s[2].transition.kind, TransitionKind::None);
    assert_eq!(s[0].layout, LayoutKind::TitleSlide);
    assert_eq!(s[1].layout, LayoutKind::TitleAndContent);
    assert_eq!(got.report.diagnostics, []);
}

// ==== Pandoc ====

#[test]
fn pandoc_title_block_slide_level_notes_and_columns_are_read() {
    let text = "% Pandoc title\n% Me\n% today\n\n# Section one\n\n## Slide A\n\n- x\n- y\n\n::: notes\nspeaker\n:::\n\n## Slide B\n\n::: columns\n::: column\nleft\n:::\n::: column\nright\n:::\n:::\n";
    let got = read(text);
    assert_eq!(got.deck.title, "Pandoc title");
    assert_eq!(
        describe(&got.deck),
        [
            "TitleSlide | title: Pandoc title | subtitle: Me | subtitle: today",
            "TitleAndContent | title: Slide A | body (bullet 0): x | body (bullet 0): y | notes \"speaker\"",
            "TwoContent | title: Slide B | body: left | body2: right",
        ]
    );
    assert_eq!(got.deck.slides[1].section.as_deref(), Some("Section one"));
    assert_eq!(got.report, ImportReport::default());
}

#[test]
fn pandoc_yaml_front_matter_makes_a_title_slide_from_author_and_date() {
    let text = "---\ntitle: Report\nsubtitle: Q3\nauthor: Ada\ndate: 2026-12-17\n---\n\n# Intro\n\nHello\n";
    let got = read(text);
    assert_eq!(got.deck.title, "Report");
    assert_eq!(
        describe(&got.deck),
        [
            "TitleSlide | title: Report | subtitle: Q3 | subtitle: Ada | subtitle: 2026-12-17",
            "TitleAndContent | title: Intro | body: Hello",
        ]
    );
}

#[test]
fn pandoc_only_slides_when_the_file_has_no_rules_and_the_level_is_the_deepest_with_text_under_it() {
    let text = "# One\n\n- a\n\n# Two\n\n- b\n";
    let got = read(text);
    assert_eq!(got.deck.slides.len(), 2);
    assert_eq!(outline(&got.deck.slides[1]), ["title: Two", "body (bullet 0): b"]);
}

// ==== the layout a slide gets ====

#[test]
fn a_layout_is_inferred_from_what_a_slide_holds_and_a_directive_wins() {
    let text = "# Title only\n\n---\n\n# With list\n\n- a\n\n---\n\n::: columns\n::: column\nleft\n:::\n::: column\nright\n:::\n:::\n\n---\n\n::: columns\n::: column\n## L\n\nleft\n:::\n::: column\n## R\n\nright\n:::\n:::\n\n---\n\n<!-- layout: section-header -->\n# Sec\n\n---\n\n<!-- layout: blank -->\n\n---\n\n\n";
    let got = read(text);
    let layouts: Vec<LayoutKind> = got.deck.slides.iter().map(|s| s.layout).collect();
    assert_eq!(
        layouts,
        [
            LayoutKind::TitleOnly,
            LayoutKind::TitleAndContent,
            LayoutKind::TwoContent,
            LayoutKind::Comparison,
            LayoutKind::SectionHeader,
            LayoutKind::Blank,
        ]
    );
}

#[test]
fn a_first_slide_with_a_title_and_one_paragraph_is_a_title_slide_and_a_later_one_is_not() {
    let text = "# Deck\n\nSubtitle\n\n---\n\n# Later\n\nOne paragraph\n";
    let got = read(text);
    assert_eq!(got.deck.slides[0].layout, LayoutKind::TitleSlide);
    assert_eq!(got.deck.slides[1].layout, LayoutKind::TitleAndContent);
}

#[test]
fn an_empty_text_is_a_deck_of_one_empty_slide_with_the_default_title() {
    for text in ["", "\n\n", "---\n---\n", "   \n"] {
        let got = read(text);
        assert_eq!(got.deck.slides.len(), 1, "{text:?}");
        assert_eq!(got.deck.title, "Untitled", "{text:?}");
        assert!(parts(&got.deck.slides[0]).is_empty());
    }
}

// ==== what is left out or cut ====

#[test]
fn pictures_that_leave_the_folder_are_refused_and_pictures_on_the_web_are_not_fetched() {
    let text = "# P\n\n![](../secret.png)\n\n![](/etc/passwd)\n\n![](https://example.com/a.png)\n\n![](media/ok.png)\n\n![](media/../../x.png)\n";
    let got = read(text);
    assert_eq!(got.media, ["media/ok.png"]);
    assert_eq!(got.report.diagnostics, [Diag::MediaRefused(3), Diag::MediaRemote(1)]);
    let slide = only_slide(&got);
    let images: Vec<String> = slide
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            ElementKind::Image { media, .. } => Some(media.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(images, ["", "", "", "media/ok.png", ""], "a picture that is not read stays as an empty one to fill");
    assert!(outline(slide).contains(&String::from("body: https://example.com/a.png")), "a picture on the web keeps its address as text");
}

#[test]
fn a_file_over_the_cap_is_read_up_to_the_cap() {
    let line = "- an item of a list that is long enough to fill the file up\n";
    let mut text = String::from("# Big\n\n");
    while text.len() < MAX_MARKDOWN_BYTES + 5_000 {
        text.push_str(line);
    }
    let whole = text.len();
    let got = read(&text);
    let cut = got.report.diagnostics.iter().find_map(|d| match d {
        Diag::FileCut { read, whole } => Some((*read, *whole)),
        _ => None,
    });
    let (read_bytes, found) = cut.expect("a cut file");
    assert!(read_bytes <= MAX_MARKDOWN_BYTES);
    assert_eq!(found, whole);
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::PartsCut { .. })), "{:?}", got.report);
    assert_eq!(got.deck.slides.len(), 1);
    assert!(parts(&got.deck.slides[0]).len() <= MAX_SLIDE_PARTS + 1);
}

#[test]
fn more_slides_than_the_cap_are_cut() {
    let mut text = String::new();
    for n in 0..MAX_SLIDES + 20 {
        text.push_str(&format!("# Slide {n}\n\n---\n\n"));
    }
    let got = read(&text);
    assert_eq!(got.deck.slides.len(), MAX_SLIDES);
    assert!(got.report.diagnostics.contains(&Diag::SlidesCut { kept: MAX_SLIDES, found: MAX_SLIDES + 20 }), "{:?}", got.report);
}

#[test]
fn a_front_matter_longer_than_the_cap_is_cut_and_the_slides_after_it_are_read() {
    let mut text = String::from("---\ntitle: Long\n");
    for n in 0..1000 {
        text.push_str(&format!("key{n}: value\n"));
    }
    text.push_str("---\n\n# After\n\n- a\n");
    let got = read(&text);
    assert!(got.report.diagnostics.contains(&Diag::FrontMatterCut), "{:?}", got.report);
    assert_eq!(got.deck.title, "Long");
    assert_eq!(outline(&got.deck.slides[got.deck.slides.len() - 1]).first().map(String::as_str), Some("title: After"));
}

#[test]
fn lists_nested_deeper_than_the_cap_are_read_at_the_deepest_level() {
    let mut text = String::from("# Deep\n\n");
    for level in 0..20 {
        text.push_str(&format!("{}- item {level}\n", "  ".repeat(level)));
    }
    let got = read(&text);
    let slide = only_slide(&got);
    let deepest = parts(slide)
        .iter()
        .filter_map(|p| match p {
            Part::Text(t) => Some(t.paragraph.level),
            _ => None,
        })
        .max();
    assert_eq!(deepest, Some(MAX_LIST_LEVEL));
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::ListLevelCut(n) if *n > 0)), "{:?}", got.report);
}

#[test]
fn divs_nested_deeper_than_the_cap_are_read_as_part_of_the_div_around_them() {
    let mut text = String::from("# Divs\n\n");
    for _ in 0..40 {
        text.push_str("::: column\n\n");
    }
    text.push_str("deep text\n\n");
    for _ in 0..40 {
        text.push_str(":::\n\n");
    }
    let got = read(&text);
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::DivDepthCut(n) if *n > 0)), "{:?}", got.report);
    assert!(MAX_DIV_DEPTH < 40);
    assert!(got.deck.slides.len() == 1);
}

#[test]
fn a_table_over_the_caps_is_cut_to_them() {
    let mut text = String::from("# T\n\n");
    let row = |cell: &str, n: usize| format!("| {} |\n", vec![cell; n].join(" | "));
    text.push_str(&row("h", 10_000));
    text.push_str(&row("---", 10_000));
    text.push_str(&row("v", 10_000));
    let got = read(&text);
    let slide = only_slide(&got);
    let rows = slide.elements.iter().find_map(|e| match &e.kind {
        ElementKind::Table { rows, .. } => Some(rows.clone()),
        _ => None,
    });
    let rows = rows.expect("a table");
    assert!(rows.iter().all(|r| r.len() <= MAX_TABLE_COLUMNS));
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::TableCut { cells, .. } if *cells > 0)), "{:?}", got.report);

    let mut text = String::from("# T\n\n| a |\n| --- |\n");
    for n in 0..MAX_TABLE_ROWS + 100 {
        text.push_str(&format!("| {n} |\n"));
    }
    let got = read(&text);
    let slide = only_slide(&got);
    let rows = slide.elements.iter().find_map(|e| match &e.kind {
        ElementKind::Table { rows, .. } => Some(rows.len()),
        _ => None,
    });
    assert_eq!(rows, Some(MAX_TABLE_ROWS));
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::TableCut { rows, .. } if *rows > 0)), "{:?}", got.report);
}

#[test]
fn a_slide_of_more_parts_than_the_cap_keeps_the_first_ones() {
    let mut text = String::from("# Many\n\n");
    for n in 0..MAX_SLIDE_PARTS + 50 {
        text.push_str(&format!("line {n}\n\n"));
    }
    let got = read(&text);
    let slide = only_slide(&got);
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::PartsCut { slide: 0, left_out } if *left_out > 0)), "{:?}", got.report);
    let all = parts(slide);
    assert!(all.len() <= MAX_SLIDE_PARTS + 1);
    assert_eq!(all.first().map(Part::outline).as_deref(), Some("title: Many"));
}

#[test]
fn a_text_longer_than_the_cap_is_cut_and_said_so() {
    let long = "x".repeat(MAX_OUTLINE_CHARS + 500);
    let text = format!("# {long}\n\n{long}\n\n<!--\n{}\n-->\n", "n".repeat(MAX_NOTES_CHARS + 500));
    let got = read(&text);
    let slide = only_slide(&got);
    assert!(slide.title().chars().count() <= MAX_OUTLINE_CHARS);
    assert!(slide.notes.chars().count() <= MAX_NOTES_CHARS);
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::TextCut(n) if *n > 0)), "{:?}", got.report);
    let title = format!("title: {}\n", "t".repeat(500));
    let got = read(&format!("---\n{title}---\n\n# a\n"));
    assert_eq!(got.deck.title.chars().count(), MAX_TITLE_CHARS);
}

#[test]
fn frames_are_held_to_the_neighbourhood_of_the_slide_and_bad_numbers_are_zero() {
    let text = "# F\n\n::: {.free x=1e30 y=-1e30 w=nan h=inf rot=abc}\n\n![](media/a.png)\n\n:::\n\n::: {.pinned x=10 y=20 w=-5 h=7}\n\n![](media/b.png)\n\n:::\n";
    let got = read(&text);
    let slide = only_slide(&got);
    let frames: Vec<Frame> = slide
        .elements
        .iter()
        .filter(|e| matches!(e.kind, ElementKind::Image { .. }))
        .map(|e| e.frame)
        .collect();
    assert_eq!(frames.len(), 2);
    // the object in the text first, then what is free
    assert_eq!((frames[0].x, frames[0].y, frames[0].w, frames[0].h), (10.0, 20.0, 0.0, 7.0));
    assert_eq!(frames[1].x, MAX_FRAME);
    assert_eq!(frames[1].y, -MAX_FRAME);
    assert_eq!((frames[1].w, frames[1].h, frames[1].rotation), (0.0, 0.0, 0.0));
}

#[test]
fn unknown_directives_and_comments_are_notes_or_ignored_and_never_fail() {
    let text = "# A\n\n<!-- layout: nonsense -->\n<!-- transition: warp 5000000 -->\n<!-- background: mauve -->\n<!-- hidden: yes -->\n\n- a\n";
    let got = read(text);
    let slide = only_slide(&got);
    assert!(slide.hidden);
    assert_eq!(slide.transition.duration_ms, 10_000);
    assert_eq!(slide.background, None);
    assert!(got.report.diagnostics.iter().any(|d| matches!(d, Diag::DirectiveIgnored(n) if *n >= 2)), "{:?}", got.report);
}

#[test]
fn animations_are_read_with_their_effect_order_and_time() {
    let text = "# A\n\n::: {.textbox x=0 y=0 w=100 h=100 anim=zoom,3,1200}\n\nhi\n\n:::\n\n::: {.textbox x=0 y=0 w=100 h=100 anim=wobble}\n\nho\n\n:::\n";
    let got = read(text);
    let slide = only_slide(&got);
    let animated: Vec<_> = slide.elements.iter().filter(|e| e.animation.is_some()).collect();
    assert_eq!(animated.len(), 1);
    let a = animated[0].animation.unwrap();
    assert_eq!((a.effect, a.order, a.duration_ms), (AnimationEffect::Zoom, 3, 1200));
}

#[test]
fn a_chart_fence_makes_a_chart_and_other_fences_a_block_of_code() {
    let text = "# C\n\n```chart\nkind: line\ntitle: Sales\n```\n\n```rust\nlet x = 1;\n```\n\n```\nplain\n```\n";
    let got = read(text);
    let slide = only_slide(&got);
    let kinds: Vec<ObjectKind> = slide.elements.iter().filter_map(Element::object_kind).collect();
    assert_eq!(kinds, [ObjectKind::Chart, ObjectKind::Code, ObjectKind::Code]);
    let chart = slide.elements.iter().find_map(|e| match &e.kind {
        ElementKind::Chart { chart, title } => Some((*chart, title.clone())),
        _ => None,
    });
    assert_eq!(chart, Some((ChartKind::Line, String::from("Sales"))));
}

#[test]
fn a_deck_that_was_read_is_a_deck_the_file_format_takes() {
    let got = read("# A\n\n![](media/a.png)\n\n```chart\nkind: bar\n```\n\n[k](azlin:writer/k)\n");
    let json = got.deck.to_json();
    let back = Deck::from_json(&json).expect("a deck file");
    assert_eq!(back.slides.len(), 1);
    assert_eq!(back.version, got.deck.required_version());
    let ids: Vec<u64> = back.slides[0].elements.iter().map(|e| e.id).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "every element has an id of its own");
}
