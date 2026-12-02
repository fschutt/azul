//! The text a paste or a read of the system clipboard carries is capped (E78 follow-up, the user's input-limits rule of
//! 2026-11-23): a clipboard of 64 MiB is cut to the limit with a diagnostic, the app stays alive.

use super::*;
use crate::managers::selection::StyledTextRun;
use azul_css::{props::basic::ColorU, AzString, OptionString};

fn plain(text: &str) -> ClipboardContent {
    ClipboardContent {
        plain_text: AzString::from(text),
        ..Default::default()
    }
}

fn run(text: &str) -> StyledTextRun {
    StyledTextRun {
        text: AzString::from(text),
        font_family: OptionString::None,
        font_size_px: 14.0,
        color: ColorU { r: 0, g: 0, b: 0, a: 255 },
        is_bold: false,
        is_italic: false,
    }
}

#[test]
fn a_text_within_the_limit_is_untouched_and_zero_is_no_limit() {
    let mut content = plain("hello");
    assert_eq!(cap_clipboard_text(&mut content, 5), None, "exactly the limit is within it");
    assert_eq!(content.plain_text.as_str(), "hello");
    let mut content = plain("hello");
    assert_eq!(cap_clipboard_text(&mut content, 0), None, "0 takes it all");
    assert_eq!(content.plain_text.as_str(), "hello");
}

#[test]
fn a_text_over_the_limit_is_cut_at_a_char_boundary_and_the_cut_is_named() {
    // `a` is one byte, `é` two: a limit of 4 falls inside the second `é`.
    let mut content = plain("aéééé");
    let cut = cap_clipboard_text(&mut content, 4).expect("cut");
    assert_eq!(content.plain_text.as_str(), "aé", "never in the middle of a character");
    assert_eq!(cut, ClipboardCut { offered: 9, kept: 3 });
    let mut content = plain("aéééé");
    let cut = cap_clipboard_text(&mut content, 5).expect("cut");
    assert_eq!(content.plain_text.as_str(), "aéé");
    assert_eq!(cut.kept, 5);
}

#[test]
fn the_rich_flavours_of_a_cut_text_are_dropped_and_what_is_no_text_stays() {
    let mut content = ClipboardContent {
        plain_text: AzString::from("0123456789"),
        styled_runs: vec![run("01234"), run("56789")].into(),
        html: OptionString::Some(AzString::from("<b>0123456789</b>")),
        link: OptionString::Some(AzString::from("https://azul.rs")),
        concealed: true,
        ..Default::default()
    };
    let cut = cap_clipboard_text(&mut content, 4).expect("cut");
    assert_eq!(cut.offered, 17, "the longest text flavour is what was offered (the HTML)");
    assert_eq!(content.plain_text.as_str(), "0123");
    assert!(content.styled_runs.as_ref().is_empty(), "the runs described the whole text");
    assert!(content.html.is_none(), "so did the HTML");
    assert_eq!(content.link.as_ref().map(AzString::as_str), Some("https://azul.rs"), "a link is no text of the paste");
    assert!(content.concealed, "the flag stays");
}

#[test]
fn an_html_flavour_over_the_limit_alone_is_dropped_and_the_plain_text_stays() {
    let mut content = ClipboardContent {
        plain_text: AzString::from("0123"),
        html: OptionString::Some(AzString::from("<p>0123</p><!-- a long comment -->")),
        ..Default::default()
    };
    let cut = cap_clipboard_text(&mut content, 8).expect("cut");
    assert_eq!(content.plain_text.as_str(), "0123", "the plain text fits");
    assert!(content.html.is_none());
    assert_eq!(cut.kept, 4);
}

extern "C" fn holds_64_mib_of_text() -> OptionClipboardContent {
    OptionClipboardContent::Some(plain(&"a".repeat(64 * 1024 * 1024)))
}

/// THE test of the rule: a clipboard of 64 MiB is cut to the limit when it is read, with the diagnostic, and the app reads on.
///
/// Mutation: `SystemClipboard::read_cut` without `cap_clipboard_text`: the content is 64 MiB.
#[test]
fn a_clipboard_of_64_mib_is_cut_to_the_limit_when_it_is_read_and_the_app_stays_alive() {
    let clipboard = SystemClipboard::new();
    clipboard.install(Some(holds_64_mib_of_text));
    assert_eq!(clipboard.max_text(), DEFAULT_MAX_CLIPBOARD_TEXT, "the default is 16 MiB");

    let (content, cut) = clipboard.read_cut().expect("a read");
    assert_eq!(content.plain_text.as_str().len(), DEFAULT_MAX_CLIPBOARD_TEXT);
    let cut = cut.expect("the diagnostic");
    assert_eq!(cut, ClipboardCut { offered: 64 * 1024 * 1024, kept: DEFAULT_MAX_CLIPBOARD_TEXT });
    assert!(
        cut.describe(DEFAULT_MAX_CLIPBOARD_TEXT, "AZ_MAX_CLIPBOARD_TEXT").contains("67108864 bytes"),
        "the diagnostic names how much was offered: {}",
        cut.describe(DEFAULT_MAX_CLIPBOARD_TEXT, "AZ_MAX_CLIPBOARD_TEXT")
    );
    // `read` reports it and goes on: the app is alive and reads again.
    assert_eq!(clipboard.read().expect("a read").plain_text.as_str().len(), DEFAULT_MAX_CLIPBOARD_TEXT);
}

/// The limit is the app's: its windows are clones of one slot, `0` takes everything, another app's slot has its own.
#[test]
fn the_limit_is_the_slots_and_zero_lifts_it() {
    let ours = SystemClipboard::new();
    let theirs = SystemClipboard::new();
    ours.install(Some(holds_64_mib_of_text));
    ours.clone().set_max_text(1024);
    assert_eq!(ours.max_text(), 1024, "a clone is the same slot");
    assert_eq!(theirs.max_text(), DEFAULT_MAX_CLIPBOARD_TEXT, "another app's slot has its own limit");
    assert_eq!(ours.read().expect("a read").plain_text.as_str().len(), 1024);
    ours.set_max_text(0);
    let (content, cut) = ours.read_cut().expect("a read");
    assert_eq!(content.plain_text.as_str().len(), 64 * 1024 * 1024, "0 takes it all");
    assert!(cut.is_none());
}
