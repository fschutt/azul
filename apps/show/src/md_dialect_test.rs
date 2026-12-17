//! The names of the Markdown form and the names other tools use for the same things.

use super::*;
use crate::model::{AnimationEffect, ShapeKind};

#[test]
fn every_layout_name_is_read_back_in_every_spelling() {
    for layout in LayoutKind::ALL {
        let name = layout_name(layout);
        assert_eq!(layout_from_name(name), Some(layout));
        assert_eq!(layout_from_name(&name.to_ascii_uppercase()), Some(layout));
        assert_eq!(layout_from_name(&name.replace('-', "_")), Some(layout));
        assert_eq!(layout_from_name(&name.replace('-', " ")), Some(layout));
        assert_eq!(layout_from_name(&format!("  {name} ")), Some(layout));
        assert_eq!(layout_from_name(layout.label()), Some(layout), "the layout's English name");
    }
}

#[test]
fn slidevs_layouts_map_to_ours_and_unknown_ones_to_none() {
    for (theirs, ours) in [
        ("cover", LayoutKind::TitleSlide),
        ("intro", LayoutKind::TitleSlide),
        ("section", LayoutKind::SectionHeader),
        ("two-cols", LayoutKind::TwoContent),
        ("default", LayoutKind::TitleAndContent),
        ("center", LayoutKind::TitleOnly),
    ] {
        assert_eq!(layout_from_name(theirs), Some(ours), "{theirs}");
    }
    assert_eq!(layout_from_name("image-right"), None);
    assert_eq!(layout_from_name(""), None);
}

#[test]
fn transitions_read_their_kind_and_their_time() {
    assert_eq!(transition_from("fade 500"), Transition { kind: TransitionKind::Fade, duration_ms: 500 });
    assert_eq!(transition_from("push 750ms"), Transition { kind: TransitionKind::Push, duration_ms: 750 });
    assert_eq!(transition_from("wipe"), Transition { kind: TransitionKind::Wipe, duration_ms: 500 });
    assert_eq!(transition_from("morph 1000").kind, TransitionKind::Morph);
    assert_eq!(transition_from("none 300"), Transition { kind: TransitionKind::None, duration_ms: 300 });
    for slidev in ["slide-left", "slide-right", "slide-up", "slide-down"] {
        assert_eq!(transition_from(slidev).kind, TransitionKind::Push, "{slidev}");
    }
    assert_eq!(transition_from("view-transition").kind, TransitionKind::None);
    assert_eq!(transition_from("").kind, TransitionKind::None);
    assert_eq!(transition_from("FADE 99999999").duration_ms, MAX_TRANSITION_MS, "a long time is cut");
    assert_eq!(transition_from("fade abc").duration_ms, 500);
    for kind in TransitionKind::ALL {
        assert_eq!(transition_from(transition_name(kind)).kind, kind);
    }
}

#[test]
fn a_size_is_read_from_its_ratio_or_its_word() {
    for (text, size) in [("16:9", SlideSize::Wide), ("16/9", SlideSize::Wide), ("widescreen", SlideSize::Wide), ("4:3", SlideSize::Standard), (" Standard ", SlideSize::Standard)] {
        assert_eq!(size_from(text), Some(size), "{text}");
    }
    assert_eq!(size_from("21:9"), None);
    for size in [SlideSize::Wide, SlideSize::Standard] {
        assert_eq!(size_from(size_name(size)), Some(size));
    }
}

#[test]
fn colours_are_read_from_hex_and_a_few_words() {
    assert_eq!(color_from("#112233"), Some(Color::rgb(0x11, 0x22, 0x33)));
    assert_eq!(color_from("#fff"), Some(Color::rgb(255, 255, 255)));
    assert_eq!(color_from("white"), Some(Color::rgb(255, 255, 255)));
    assert_eq!(color_from("Black"), Some(Color::rgb(0, 0, 0)));
    assert_eq!(color_from("#12"), None);
    assert_eq!(color_from("112233"), None, "a colour is written with its #");
    assert_eq!(color_from("mauve"), None);
}

#[test]
fn a_background_is_a_colour_two_colours_or_a_picture_with_a_fit() {
    assert_eq!(
        background_from("#112233"),
        Some(BackgroundValue::Ground(Background::Solid { color: Color::rgb(0x11, 0x22, 0x33) }))
    );
    assert_eq!(
        background_from("#112233 #445566"),
        Some(BackgroundValue::Ground(Background::Gradient { from: Color::rgb(0x11, 0x22, 0x33), to: Color::rgb(0x44, 0x55, 0x66) }))
    );
    assert_eq!(background_from("media/bg.png cover"), Some(BackgroundValue::Picture("media/bg.png".to_string(), ImageFit::Cover)));
    assert_eq!(background_from("media/bg.png contain"), Some(BackgroundValue::Picture("media/bg.png".to_string(), ImageFit::Contain)));
    assert_eq!(background_from("media/bg.png"), Some(BackgroundValue::Picture("media/bg.png".to_string(), ImageFit::Cover)));
    assert_eq!(background_from("\"bg.jpg\""), Some(BackgroundValue::Picture("bg.jpg".to_string(), ImageFit::Cover)));
    assert_eq!(background_from("https://example.com/x"), Some(BackgroundValue::Picture("https://example.com/x".to_string(), ImageFit::Cover)));
    assert_eq!(background_from("something"), None);
    assert_eq!(background_from(""), None);
}

#[test]
fn marps_background_keywords_are_read_from_the_alt_text() {
    assert_eq!(bg_keywords("bg"), Some(BgKeywords { fit: None, side: None }));
    assert_eq!(bg_keywords("bg right"), Some(BgKeywords { fit: None, side: Some(Side::Right) }));
    assert_eq!(bg_keywords("BG left fit"), Some(BgKeywords { fit: Some(ImageFit::Contain), side: Some(Side::Left) }));
    assert_eq!(bg_keywords("bg cover blur:5px"), Some(BgKeywords { fit: Some(ImageFit::Cover), side: None }));
    assert_eq!(bg_keywords("a chart"), None);
    assert_eq!(bg_keywords("fit bg"), None, "the word bg comes first");
    assert_eq!(bg_keywords(""), None);
}

#[test]
fn a_fit_has_a_name_that_reads_back() {
    for fit in [ImageFit::Contain, ImageFit::Cover, ImageFit::Stretch] {
        assert_eq!(fit_from(fit_name(fit)), Some(fit));
    }
    assert_eq!(fit_from("fit"), Some(ImageFit::Contain));
    assert_eq!(fit_from("zoom"), None);
}

#[test]
fn a_video_is_told_by_its_extension() {
    for yes in ["a.mp4", "a/b.WEBM", "x.mov", "x.m4v", "x.ogv"] {
        assert!(is_video_path(yes), "{yes}");
    }
    for no in ["a.png", "mp4", "a.mp4.png", "", "video"] {
        assert!(!is_video_path(no), "{no}");
    }
}

#[test]
fn a_picture_path_beside_the_file_is_kept_and_anything_that_leaves_the_folder_is_refused() {
    assert_eq!(media_ref("media/a.png"), MediaRef::Local("media/a.png".to_string()));
    assert_eq!(media_ref("./media/a.png"), MediaRef::Local("media/a.png".to_string()));
    assert_eq!(media_ref("media/a%20b.png"), MediaRef::Local("media/a b.png".to_string()));
    assert_eq!(media_ref("  a.png "), MediaRef::Local("a.png".to_string()));
    for bad in [
        "../secret.png",
        "media/../../x.png",
        "/etc/passwd",
        "\\\\host\\share\\x.png",
        "C:\\x.png",
        "C:/x.png",
        "media\\a.png",
        "media//a.png",
        "media/",
        "file:///etc/passwd",
        "a\u{0}b.png",
        "",
    ] {
        assert_eq!(media_ref(bad), MediaRef::Refused, "{bad:?}");
    }
    assert_eq!(media_ref(&"a".repeat(MAX_MARKDOWN_VALUE_CHARS + 1)), MediaRef::Refused);
    assert!(matches!(media_ref("http://example.com/a.png"), MediaRef::Remote(_)));
    assert!(matches!(media_ref("HTTPS://example.com/a.png"), MediaRef::Remote(_)));
    assert!(matches!(media_ref("data:image/png;base64,AAAA"), MediaRef::Remote(_)));
    let long = format!("https://example.com/{}", "a".repeat(5_000));
    let MediaRef::Remote(cut) = media_ref(&long) else { panic!("remote") };
    assert_eq!(cut.chars().count(), MAX_MARKDOWN_VALUE_CHARS);
}

#[test]
fn model_names_travel_as_the_deck_file_writes_them() {
    assert_eq!(enum_name(&AnimationEffect::FlyIn), "fly_in");
    assert_eq!(enum_from::<AnimationEffect>("Fly_In"), Some(AnimationEffect::FlyIn));
    assert_eq!(enum_from::<AnimationEffect>("wobble"), None);
    assert_eq!(enum_name(&ShapeKind::RoundRect), "round_rect");
    assert_eq!(enum_from::<ShapeKind>("line_arrow"), Some(ShapeKind::LineArrow));
    assert_eq!(enum_from::<crate::model::ChartKind>(" pie "), Some(crate::model::ChartKind::Pie));
}
