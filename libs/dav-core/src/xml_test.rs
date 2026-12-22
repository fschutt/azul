use super::{conditions, escape, multistatus, CAL, DAV};

/// As Nextcloud (sabre/dav) answers.
const ANSWER: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:x="urn:x">
 <d:response><d:href>/dav/a%20b.ics</d:href>
  <d:propstat><d:prop><d:getetag>&quot;e1&quot;</d:getetag><cal:calendar-data>BEGIN:VCALENDAR&#13;
SUMMARY:a &amp; b<![CDATA[ <c>]]></cal:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><x:color/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response><d:href>/dav/gone.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>
 <d:sync-token> http://sabre.io/ns/sync/7 </d:sync-token>
</d:multistatus>"#;

#[test]
fn an_answer_is_read_with_what_is_there_and_what_is_gone() {
    let multi = multistatus(ANSWER.as_bytes()).unwrap();
    assert_eq!(multi.sync_token.as_deref(), Some("http://sabre.io/ns/sync/7"));
    let [there, gone] = multi.said.as_slice() else { panic!("{multi:?}") };
    assert_eq!((there.href.as_str(), there.status), ("/dav/a%20b.ics", None));
    assert_eq!(there.text(DAV, "getetag").as_deref(), Some("\"e1\""));
    assert_eq!(there.text(CAL, "calendar-data").as_deref(), Some("BEGIN:VCALENDAR\r\nSUMMARY:a & b <c>"));
    assert!(there.prop("urn:x", "color").is_none(), "a property the server does not have");
    assert_eq!((gone.href.as_str(), gone.status), ("/dav/gone.ics", Some(404)));
}

#[test]
fn a_hostile_answer_is_refused() {
    let bomb = r#"<!DOCTYPE x [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;">]><d:multistatus xmlns:d="DAV:">&b;</d:multistatus>"#;
    assert!(multistatus(bomb.as_bytes()).is_err());
    assert!(multistatus(b"<html><body>Welcome to the hotel network</body></html>").is_err());
    assert!(multistatus(b"").is_err());
    assert!(multistatus(b"\xff\xfe<").is_err());
}

/// What lies deeper than any answer is left out; the rest of the answer counts.
#[test]
fn a_very_deep_answer_is_read_down_to_the_cap() {
    let deep = format!(
        "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>/a.vcf</d:href><d:propstat><d:prop><d:x>{}{}</d:x></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>",
        "<d:a>".repeat(900),
        "</d:a>".repeat(900)
    );
    let multi = multistatus(deep.as_bytes()).unwrap();
    let mut el = multi.said[0].prop(DAV, "x").unwrap();
    let mut depth = 0;
    while let Some(below) = el.children.first() {
        el = below;
        depth += 1;
    }
    assert!((40..=super::XML_DEPTH_MAX).contains(&depth), "{depth}");
}

#[test]
fn the_conditions_of_an_error() {
    let body = br#"<d:error xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><c:no-uid-conflict><d:href>/dav/x.ics</d:href></c:no-uid-conflict></d:error>"#;
    let all = conditions(body);
    assert!(all[0].is(CAL, "no-uid-conflict"));
    assert_eq!(all[0].hrefs(), vec!["/dav/x.ics"]);
    assert!(conditions(b"sorry").is_empty());
}

#[test]
fn text_in_a_request_stays_text() {
    assert_eq!(escape("a<b>&\"\u{1}c"), "a&lt;b&gt;&amp;&quot;c");
}
