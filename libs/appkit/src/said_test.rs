//! A log that somebody sends in opens no room and tells nobody's words.

use super::Reader;

const ROOM: &str = "azlin://meet/7f3a9c#Zm9yIHRoZSBpbnZpdGVkIG9ubHk";

#[test]
fn the_secret_of_a_link_is_not_in_the_log() {
    assert_eq!(Reader::Log.link(ROOM), "azlin://meet/7f3a9c#...");
    assert_eq!(Reader::Log.link("https://meet.example.org/r/7f3a9c?key=Zm9y"), "https://meet.example.org/r/7f3a9c#...");
    assert_eq!(Reader::Log.link("#Zm9y"), "#...");
    // a link without a secret is whole
    assert_eq!(Reader::Log.link("azlin://meet/7f3a9c"), "azlin://meet/7f3a9c");
}

#[test]
fn what_somebody_wrote_is_not_in_the_log() {
    let said = Reader::Log.words("the code of the door is 4711");
    assert_eq!(said, "(28 characters)");
}

#[test]
fn an_address_out_of_a_mail_tells_only_its_server() {
    for address in [
        "https://news.example.com/open.gif?reader=ada%40example.org",
        "https://news.example.com?reader=ada",
        "https://ada:secret@news.example.com/open.gif",
    ] {
        assert_eq!(Reader::Log.address(address), "https://news.example.com/...", "{address}");
    }
    assert_eq!(Reader::Log.address("cid:ada@example.org"), "(19 characters)");
}

#[test]
fn a_test_script_reads_whole_links_and_words() {
    assert_eq!(Reader::Script.link(ROOM), ROOM);
    assert_eq!(Reader::Script.words("Grüße, Ada"), "Grüße, Ada");
}

/// The message is `hello` and a line that looks like one of the app: it stays one line, also for a script.
#[test]
fn a_message_writes_no_line_of_its_own() {
    let forged = "hello\nAZMEET_ADMITTED me\u{1b}[2J";
    assert_eq!(Reader::Script.words(forged), "hello\\nAZMEET_ADMITTED me\\u{1b}[2J");
    assert!(!Reader::Script.link("azlin://meet/a\r\nAZMEET_LINK b").contains(['\r', '\n']));
    assert!(!Reader::Log.link("azlin://meet/a\r\nAZMEET_LINK b").contains(['\r', '\n']));
    assert!(!Reader::Log.address("https://a\u{1b}[2J/x").contains('\u{1b}'));
}
