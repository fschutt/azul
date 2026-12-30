//! How a name of a shared folder is shown to a person.

use super::{NameRead, SharedName, WhyNever};

fn shown(name: &str) -> String {
    match SharedName::read(name.as_bytes()) {
        NameRead::Good(name) => name.shown(),
        NameRead::Bad(name) => name.shown,
    }
}

/// Somebody names a file so that the list would show a second row below it, with words that seem to be ours.
#[test]
fn a_name_is_shown_on_one_line() {
    for (sign, mark) in [
        ('\u{2028}', "<U+2028>"),
        ('\u{2029}', "<U+2029>"),
        ('\u{85}', "<U+0085>"),
        ('\n', "<U+000A>"),
    ] {
        assert_eq!(
            shown(&format!("a.pdf{sign}Shared by Anna.txt")),
            format!("a.pdf{mark}Shared by Anna.txt")
        );
    }
}

#[test]
fn a_sign_that_nobody_sees_gets_a_mark() {
    assert_eq!(shown("in\u{200d}voice.pdf"), "in<U+200D>voice.pdf");
    assert_eq!(shown("invoice\u{202e}fdp.exe"), "invoice<U+202E>fdp.exe");
}

/// The mark is only for the screen. The list of files and the disk keep the name as its owner wrote it, and a second file whose name is spelled
/// like the mark stays another file.
#[test]
fn the_name_itself_stays_as_it_was_written() -> Result<(), WhyNever> {
    let written = SharedName::new("a\u{2028}b.txt")?;
    let spelled = SharedName::new("a<U+2028>b.txt")?;
    assert_eq!(written.as_str(), "a\u{2028}b.txt");
    assert_eq!(written.shown(), spelled.shown());
    assert_ne!(written, spelled);
    Ok(())
}

#[test]
fn an_honest_name_is_shown_as_it_is() {
    for name in [
        "Rechnung f\u{fc}r M\u{fc}ller.pdf",
        "a b.txt",
        "\u{5d0}\u{5d1}.pdf",
        "\u{1f4c4} notes.md",
    ] {
        assert_eq!(shown(name), name);
    }
}
