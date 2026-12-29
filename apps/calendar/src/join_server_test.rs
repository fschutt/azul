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

fn host(named: &Named) -> &str {
    match named {
        Named::Known => "",
        Named::Unknown(origin) | Named::Open(origin) => &origin.host,
    }
}

#[test]
fn a_server_that_a_file_names_is_asked_about_before_azmeet_goes_there() {
    let named = check(&server_in_a_file("https://meet.evil.example"), OWN, "");
    assert!(matches!(named, Named::Unknown(_)), "{named:?}");
    assert_eq!(host(&named), "meet.evil.example");
    // The own one, in any spelling, and an event without a server.
    for known in ["https://meet.example.com/", "HTTPS://Meet.Example.com/base", ""] {
        assert_eq!(check(known, OWN, ""), Named::Known, "{known:?}");
    }
}

#[test]
fn a_server_without_encryption_is_refused_but_for_this_computer() {
    for open in ["http://10.0.0.5", "http://meet.evil.example", "http://localhost.evil.example", "http://127.0.0.1.evil.example:80"] {
        let named = check(&server_in_a_file(open), OWN, "");
        assert!(matches!(named, Named::Open(_)), "{open}: {named:?}");
    }
    for here in ["http://127.0.0.1:8787", "http://localhost", "http://[::1]:9000"] {
        assert!(matches!(check(here, OWN, ""), Named::Unknown(_)), "{here}");
        assert_eq!(check(here, here, ""), Named::Known, "the own server of somebody who runs one here");
    }
    // The own server without encryption is the person's own choice, the same host with less than it is not.
    assert!(matches!(check("http://meet.example.com", OWN, ""), Named::Open(_)));
}

#[test]
fn the_question_names_the_host_that_is_asked_and_no_other() {
    // A reader sees "meet.example.com" first in both; the computer would go to evil.example.
    for trick in ["https://meet.example.com@evil.example", "https://meet.example.com\\@evil.example"] {
        assert_eq!(check(trick, OWN, ""), Named::Known, "no address: AzMeet takes the own server");
        assert_eq!(meet_rooms::normalize_server(trick), None, "and the switch for it is left out");
    }
}

#[test]
fn a_yes_holds_for_this_server_and_the_list_stays_short() {
    let yes = |text: &str, server: &str| settings::with_line(text, &agreed_line(text, &Origin::of(server).expect("a server")));
    let mut text = yes("view=week\n", "https://meet.partner.example/base");
    assert_eq!(check("https://meet.partner.example", OWN, &text), Named::Known);
    assert!(matches!(check("https://meet.partner.example:8443", OWN, &text), Named::Unknown(_)));
    assert!(matches!(check("http://meet.partner.example", OWN, &text), Named::Open(_)));
    for n in 0..20 {
        text = yes(&text, &format!("https://meet{n}.example"));
    }
    assert_eq!(agreed(&text).len(), AGREED_KEPT);
    assert_eq!(check("https://meet19.example", OWN, &text), Named::Known, "the last one is kept");
    assert_eq!(settings::value(&text, settings::VIEW_KEY), Some("week"), "every other setting stays");
}
