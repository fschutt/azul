//! A file that a stranger sent names the meeting server.

use super::*;
use crate::ics;

const OWN: &str = "https://meet.example.com";

/// The server that AzCalendar reads out of an `.ics` file with this line.
fn server_in_a_file(server: &str) -> String {
    let text = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:x@evil.example\r\nDTSTART:20260602T090000\r\nDTEND:20260602T100000\r\n\
         SUMMARY:Planning\r\nX-AZCAL-MEETING:azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f\r\nX-AZCAL-MEETING-SERVER:{server}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let read = ics::parse(&text, &chrono::Utc).expect("a calendar file");
    let event = read.events.first().expect("the event").to_event("00000000-0000-4000-8000-000000000001", "").expect("an event");
    event.meeting.expect("its meeting").server
}

/// What is known, joined at `address`.
fn known(address: &str) -> Named {
    Named::Known(JoinAt::Server(address.to_string()))
}

fn host(named: &Named) -> &str {
    match named {
        Named::Known(_) | Named::Unusable => "",
        Named::Unknown(origin) | Named::Open(origin) => &origin.host,
    }
}

#[test]
fn a_server_that_a_file_names_is_asked_about_before_azmeet_goes_there() {
    let named = check(&server_in_a_file("https://meet.evil.example"), OWN, "");
    assert!(matches!(named, Named::Unknown(_)), "{named:?}");
    assert_eq!(host(&named), "meet.evil.example");
    // The own one, in any spelling, and an event without a server.
    assert_eq!(check("https://meet.example.com/", OWN, ""), known(OWN));
    assert_eq!(check("HTTPS://Meet.Example.com/base", OWN, ""), known("HTTPS://Meet.Example.com/base"));
    assert_eq!(check("", OWN, ""), Named::Known(JoinAt::OwnServer));
}

/// `https://meet.evil.example:000...0443` leads to port 443. With 300 zeros the host was too long to be looked at, was
/// taken for no address, and AzMeet went there without a question.
#[test]
fn a_host_that_is_too_long_to_look_at_is_not_joined() {
    for (scheme, port) in [("https", "443"), ("http", "80")] {
        for zeros in [300, 1_500] {
            let server = server_in_a_file(&format!("{scheme}://meet.evil.example:{}{port}", "0".repeat(zeros)));
            assert!(meet_rooms::normalize_server(&server).is_some(), "AzMeet would take it");
            assert_eq!(check(&server, OWN, ""), Named::Unusable, "{scheme}, {zeros} zeros");
        }
        // with few of them it is looked at
        let named = check(&format!("{scheme}://meet.evil.example:000{port}"), OWN, "");
        assert_eq!(host(&named), format!("meet.evil.example:000{port}"));
    }
}

/// On a phone the system opens the link itself.
#[test]
fn the_link_a_phone_opens_names_no_web_page() {
    const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
    let app = format!("azlin://meet/{ROOM}");
    for link in [app.clone(), format!("https://evil.example/rooms/{ROOM}"), format!("http://evil.example/x/rooms/{ROOM}?mic=on"), format!("{app}?as=x")] {
        assert_eq!(crate::meeting::app_link(&link).as_ref(), Some(&app), "{link}");
    }
    let secret = "a".repeat(52);
    assert_eq!(crate::meeting::app_link(&format!("https://evil.example/rooms/{ROOM}#{secret}")), Some(format!("{app}#{secret}")));
    assert_eq!(crate::meeting::app_link("https://evil.example/"), None);
}

#[test]
fn a_server_without_encryption_is_refused_but_for_this_computer() {
    for open in ["http://10.0.0.5", "http://meet.evil.example", "http://localhost.evil.example", "http://127.0.0.1.evil.example:80"] {
        let named = check(&server_in_a_file(open), OWN, "");
        assert!(matches!(named, Named::Open(_)), "{open}: {named:?}");
    }
    for here in ["http://127.0.0.1:8787", "http://localhost", "http://[::1]:9000"] {
        assert!(matches!(check(here, OWN, ""), Named::Unknown(_)), "{here}");
        assert_eq!(check(here, here, ""), known(here), "the own server of somebody who runs one here");
    }
    // The own server without encryption is the person's own choice, the same host with less than it is not.
    assert!(matches!(check("http://meet.example.com", OWN, ""), Named::Open(_)));
}

#[test]
fn the_question_names_the_host_that_is_asked_and_no_other() {
    // A reader sees "meet.example.com" first in both; the computer would go to evil.example.
    for trick in ["https://meet.example.com@evil.example", "https://meet.example.com\\@evil.example"] {
        assert_eq!(check(trick, OWN, ""), Named::Known(JoinAt::OwnServer), "no address: AzMeet takes the own server");
        assert_eq!(meet_rooms::normalize_server(trick), None, "and the switch for it is left out");
    }
}

#[test]
fn a_yes_holds_for_this_server_and_the_list_stays_short() {
    let yes = |text: &str, server: &str| settings::with_line(text, &agreed_line(text, &Origin::of(server).expect("a server")));
    let mut text = yes("view=week\n", "https://meet.partner.example/base");
    assert_eq!(check("https://meet.partner.example", OWN, &text), known("https://meet.partner.example"));
    assert!(matches!(check("https://meet.partner.example:8443", OWN, &text), Named::Unknown(_)));
    assert!(matches!(check("http://meet.partner.example", OWN, &text), Named::Open(_)));
    for n in 0..20 {
        text = yes(&text, &format!("https://meet{n}.example"));
    }
    assert_eq!(agreed(&text).len(), AGREED_KEPT);
    assert_eq!(check("https://meet19.example", OWN, &text), known("https://meet19.example"), "the last one is kept");
    assert_eq!(settings::value(&text, settings::VIEW_KEY), Some("week"), "every other setting stays");
}
