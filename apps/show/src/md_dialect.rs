//! The names the Markdown form uses and the names other slide tools use for the same things
//! (Marp, reveal.js, Slidev, Pandoc): layouts, transitions, slide sizes, backgrounds, picture
//! paths. Written from the tools' public documentation; the words are ours. Plain Rust.

use serde::{de::DeserializeOwned, Serialize};

use crate::{
    limits::MAX_MARKDOWN_VALUE_CHARS,
    model::{Background, Color, ImageFit, LayoutKind, SlideSize, Transition, TransitionKind},
};

/// The name the deck file gives a value of a model enum (`fly_in`, `round_rect`, `bar`).
#[must_use]
pub fn enum_name<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The value of a model enum a name stands for.
#[must_use]
pub fn enum_from<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(name.trim().to_ascii_lowercase())).ok()
}

/// The name of a layout in a directive (`<!-- layout: two-content -->`).
#[must_use]
pub const fn layout_name(layout: LayoutKind) -> &'static str {
    match layout {
        LayoutKind::TitleSlide => "title-slide",
        LayoutKind::TitleAndContent => "title-and-content",
        LayoutKind::SectionHeader => "section-header",
        LayoutKind::TwoContent => "two-content",
        LayoutKind::Comparison => "comparison",
        LayoutKind::TitleOnly => "title-only",
        LayoutKind::Blank => "blank",
    }
}

/// The layout a directive names: one of ours (`two-content`, `Two Content`, `two_content`), or what
/// Slidev calls its layouts (`cover` and `intro` are title slides, `section` a section header,
/// `two-cols` two content, `default` title and content, `center` title only).
#[must_use]
pub fn layout_from_name(name: &str) -> Option<LayoutKind> {
    let key: String = name
        .trim()
        .chars()
        .map(|c| if c == '_' || c == ' ' { '-' } else { c.to_ascii_lowercase() })
        .collect();
    LayoutKind::ALL
        .into_iter()
        .find(|l| layout_name(*l) == key)
        .or(match key.as_str() {
            "cover" | "intro" | "title" => Some(LayoutKind::TitleSlide),
            "section" => Some(LayoutKind::SectionHeader),
            "two-cols" | "two-columns" => Some(LayoutKind::TwoContent),
            "default" | "content" => Some(LayoutKind::TitleAndContent),
            "center" => Some(LayoutKind::TitleOnly),
            _ => None,
        })
}

/// The name of a transition kind in a directive.
#[must_use]
pub const fn transition_name(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::None => "none",
        TransitionKind::Fade => "fade",
        TransitionKind::Push => "push",
        TransitionKind::Wipe => "wipe",
        TransitionKind::Morph => "morph",
    }
}

/// The longest a transition plays, in milliseconds.
pub const MAX_TRANSITION_MS: u32 = 10_000;

/// Reads `fade 500`, `push`, `wipe 300`, or what Slidev writes (`fade`, `slide-left`, `slide-right`,
/// `slide-up`, `slide-down` are a push, anything else no transition).
#[must_use]
pub fn transition_from(text: &str) -> Transition {
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or("none").to_ascii_lowercase();
    let kind = match name.as_str() {
        "none" => TransitionKind::None,
        "fade" | "fade-out" => TransitionKind::Fade,
        "push" | "slide-left" | "slide-right" | "slide-up" | "slide-down" => TransitionKind::Push,
        "wipe" => TransitionKind::Wipe,
        "morph" => TransitionKind::Morph,
        _ => TransitionKind::None,
    };
    let default = Transition::default().duration_ms;
    let duration_ms = words
        .next()
        .and_then(|w| w.trim_end_matches("ms").parse::<u32>().ok())
        .map_or(default, |ms| ms.min(MAX_TRANSITION_MS));
    Transition { kind, duration_ms }
}

/// The size as the front matter says it: `16:9` or `4:3`.
#[must_use]
pub const fn size_name(size: SlideSize) -> &'static str {
    match size {
        SlideSize::Wide => "16:9",
        SlideSize::Standard => "4:3",
    }
}

/// Reads `16:9`, `4:3` and the words some tools use.
#[must_use]
pub fn size_from(text: &str) -> Option<SlideSize> {
    match text.trim().to_ascii_lowercase().replace('/', ":").as_str() {
        "16:9" | "wide" | "widescreen" | "16x9" => Some(SlideSize::Wide),
        "4:3" | "standard" | "4x3" => Some(SlideSize::Standard),
        _ => None,
    }
}

/// A colour a directive names: `#rgb`, `#rrggbb` and a few words.
#[must_use]
pub fn color_from(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.starts_with('#') {
        return Color::parse(text);
    }
    let rgb = match text.to_ascii_lowercase().as_str() {
        "white" => (255, 255, 255),
        "black" => (0, 0, 0),
        "red" => (200, 40, 40),
        "green" => (50, 140, 60),
        "blue" => (40, 80, 190),
        "yellow" => (240, 200, 40),
        "orange" => (240, 140, 30),
        "gray" | "grey" => (128, 128, 128),
        "purple" => (120, 60, 160),
        _ => return None,
    };
    Some(Color::rgb(rgb.0, rgb.1, rgb.2))
}

/// What a `background` directive names.
#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundValue {
    Ground(Background),
    /// A picture by its path and how it fills the slide.
    Picture(String, ImageFit),
}

/// The fit a keyword names: `cover`, `contain`, `fit`, `stretch`.
#[must_use]
pub fn fit_from(word: &str) -> Option<ImageFit> {
    match word.to_ascii_lowercase().as_str() {
        "cover" => Some(ImageFit::Cover),
        "contain" | "fit" => Some(ImageFit::Contain),
        "stretch" | "100%" => Some(ImageFit::Stretch),
        _ => None,
    }
}

/// The name of a fit as the directive writes it.
#[must_use]
pub const fn fit_name(fit: ImageFit) -> &'static str {
    match fit {
        ImageFit::Contain => "contain",
        ImageFit::Cover => "cover",
        ImageFit::Stretch => "stretch",
    }
}

/// Reads a `background` directive: `#112233`, two colours for a gradient, or a picture path with an
/// optional fit (`media/bg.png cover`).
#[must_use]
pub fn background_from(text: &str) -> Option<BackgroundValue> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let first = *words.first()?;
    if let Some(from) = color_from(first) {
        if let Some(to) = words.get(1).and_then(|w| color_from(w)) {
            return Some(BackgroundValue::Ground(Background::Gradient { from, to }));
        }
        return Some(BackgroundValue::Ground(Background::Solid { color: from }));
    }
    // a picture: a path with a dot in its last part, or a quoted/url-like value
    let path = first.trim_matches(['"', '\'']);
    let looks_like_file = path.rsplit('/').next().is_some_and(|name| name.contains('.')) || path.contains("://");
    if looks_like_file {
        let fit = words.get(1).and_then(|w| fit_from(w)).unwrap_or(ImageFit::Cover);
        return Some(BackgroundValue::Picture(path.to_string(), fit));
    }
    None
}

/// What the alt text of a Marp picture says (`![bg right fit](x.png)`): whether it is a background
/// and, if so, its fit and the side it takes when the slide is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgKeywords {
    pub fit: Option<ImageFit>,
    pub side: Option<Side>,
}

/// Which side of a split slide a background picture takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The keywords of a Marp background picture; `None` when the alt text does not start a `bg` word.
#[must_use]
pub fn bg_keywords(alt: &str) -> Option<BgKeywords> {
    let mut words = alt.split_whitespace();
    if !words.next().is_some_and(|w| w.eq_ignore_ascii_case("bg")) {
        return None;
    }
    let mut keywords = BgKeywords { fit: None, side: None };
    for word in words {
        match word.to_ascii_lowercase().as_str() {
            "left" => keywords.side = Some(Side::Left),
            "right" => keywords.side = Some(Side::Right),
            other => {
                if let Some(fit) = fit_from(other) {
                    keywords.fit = Some(fit);
                }
            }
        }
    }
    Some(keywords)
}

/// Whether a path names a video by its extension.
#[must_use]
pub fn is_video_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ["mp4", "webm", "mov", "m4v", "ogv"]
        .iter()
        .any(|ext| lower.rsplit_once('.').is_some_and(|(_, e)| e == *ext))
}

/// What a picture's address in a Markdown file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaRef {
    /// A file beside the Markdown file, under this key (`media/name.png`).
    Local(String),
    /// An address on the web or a `data:` value: the file is not fetched.
    Remote(String),
    /// A path that leaves the folder, is absolute, or is too long.
    Refused,
}

/// Reads a picture's address: percent-escapes of blanks undone, `./` dropped. A path with `..`, an
/// absolute path, a drive, a backslash or a control character, or one longer than
/// [`MAX_MARKDOWN_VALUE_CHARS`], is refused: a file from outside names files beside it only.
#[must_use]
pub fn media_ref(src: &str) -> MediaRef {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return MediaRef::Remote(src.chars().take(MAX_MARKDOWN_VALUE_CHARS).collect());
    }
    if src.is_empty() || src.chars().count() > MAX_MARKDOWN_VALUE_CHARS {
        return MediaRef::Refused;
    }
    let decoded = src.replace("%20", " ");
    let path = decoded.strip_prefix("./").unwrap_or(&decoded);
    let bad = path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| part == ".." || part.is_empty());
    if bad {
        MediaRef::Refused
    } else {
        MediaRef::Local(path.to_string())
    }
}

#[cfg(test)]
#[path = "md_dialect_test.rs"]
mod md_dialect_test;
