//! CalDAV and CardDAV requests as Apple Calendar and Contacts, Thunderbird and DAVx5 send them,
//! against drives in memory: what the bridge answers, what lands in AzCalendar's and AzContacts'
//! files.

use azcal_core::{
    calendars::{self, Colour},
    event::{self, Meeting},
};
use azul_pim::{
    task::{self, Subtask, Task, TaskList},
    task_store,
};
use chrono::{NaiveDate, NaiveTime};

use super::*;
use crate::memory::MemoryDrive;

const ADDRESS: &str = "ada@example.org";
/// An event of the default calendar, one of Work, Work, a contact.
const EVENT: &str = "0b7e3c2a-4f1d-4c8e-9a6b-2d5f8e1c3a70";
const WORK_EVENT: &str = "5c1d9e2f-8a3b-4d6c-b7e4-1f2a3b4c5d6e";
const WORK: &str = "9d4c1f3a-2b5e-4c7d-8e9f-0a1b2c3d4e5f";
const CARD: &str = "3f2a1b0c-9d8e-4f7a-b6c5-d4e3f2a1b0c9";
const MEETING_EVENT: &str = "7a6b5c4d-3e2f-4a1b-9c8d-7e6f5a4b3c2d";
const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";

/// A card as AzContacts writes it (vCard 4.0).
const CARD_TEXT: &str = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:3f2a1b0c-9d8e-4f7a-b6c5-d4e3f2a1b0c9\r\n\
    FN:Grace Hopper\r\nN:Hopper;Grace;;;\r\nEMAIL:grace@example.org\r\nEND:VCARD\r\n";

const PRINCIPAL_PROPS: &str = "<?xml version=\"1.0\"?><D:propfind xmlns:D=\"DAV:\" \
    xmlns:C=\"urn:ietf:params:xml:ns:caldav\" xmlns:CR=\"urn:ietf:params:xml:ns:carddav\"><D:prop>\
    <D:current-user-principal/><D:resourcetype/><D:displayname/><C:calendar-home-set/>\
    <C:calendar-user-address-set/><CR:addressbook-home-set/><C:schedule-inbox-URL/></D:prop></D:propfind>";

const CALENDAR_PROPS: &str = "<?xml version=\"1.0\"?><D:propfind xmlns:D=\"DAV:\" \
    xmlns:C=\"urn:ietf:params:xml:ns:caldav\" xmlns:CS=\"http://calendarserver.org/ns/\" \
    xmlns:A=\"http://apple.com/ns/ical/\"><D:prop><D:resourcetype/><D:displayname/><D:getetag/>\
    <CS:getctag/><A:calendar-color/><C:supported-calendar-component-set/>\
    <D:current-user-privilege-set/></D:prop></D:propfind>";

const BOOK_PROPS: &str = "<?xml version=\"1.0\"?><D:propfind xmlns:D=\"DAV:\" \
    xmlns:CS=\"http://calendarserver.org/ns/\"><D:prop><D:resourcetype/><D:getetag/><CS:getctag/>\
    </D:prop></D:propfind>";

/// Thunderbird's new event.
const DENTIST: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Mozilla.org/NONSGML Mozilla Calendar V1.1//EN\r\n\
    BEGIN:VEVENT\r\nUID:dentist@thunderbird\r\nDTSTAMP:20260930T120000Z\r\nDTSTART:20261002T100000\r\n\
    DTEND:20261002T110000\r\nSUMMARY:Dentist\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

/// Apple Calendar's weekly event with one occurrence moved a day.
const WEEKLY: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Apple Inc.//macOS 15//EN\r\n\
    BEGIN:VEVENT\r\nUID:yoga@apple\r\nDTSTAMP:20260930T120000Z\r\nDTSTART:20261001T180000\r\n\
    DTEND:20261001T190000\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Yoga\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:yoga@apple\r\nDTSTAMP:20260930T120000Z\r\nRECURRENCE-ID:20261008T180000\r\n\
    DTSTART:20261009T180000\r\nDTEND:20261009T190000\r\nSUMMARY:Yoga (Friday)\r\nEND:VEVENT\r\n\
    END:VCALENDAR\r\n";

fn day(year: i32, month: u32, date: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, date).unwrap()
}

fn at(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
}

struct Fixture {
    contacts: Arc<MemoryDrive>,
    calendar: Arc<MemoryDrive>,
    pim: Pim,
}

/// A contact (and two files that are none), the default calendar with one event, Work with one.
fn fixture() -> Fixture {
    let contacts = Arc::new(MemoryDrive::new());
    contacts.set_now(1_790_843_400);
    contacts.put(&format!("contacts/{CARD}.vcf"), CARD_TEXT.as_bytes()).unwrap();
    contacts.put("contacts/readme.txt", b"not a card").unwrap();
    contacts.put("contacts/old/x.vcf", CARD_TEXT.as_bytes()).unwrap();
    let calendar = Arc::new(MemoryDrive::new());
    calendar.set_now(1_790_843_400);
    let standup = Event::create(EVENT, "Standup", day(2026, 10, 1), at(9, 0), at(9, 15), None).unwrap();
    calendar.put(&event::object_key(EVENT), event::to_json(&standup).as_bytes()).unwrap();
    let work = Calendar {
        id: WORK.to_string(),
        name: String::from("Work"),
        colour: Colour::Green,
    };
    calendar.put(&calendars::object_key(WORK), calendars::to_json(&work).as_bytes()).unwrap();
    let mut review = Event::create(WORK_EVENT, "Review", day(2026, 10, 2), at(14, 0), at(15, 0), None).unwrap();
    review.calendar = WORK.to_string();
    let review = review.check().unwrap();
    calendar.put(&event::object_key(WORK_EVENT), event::to_json(&review).as_bytes()).unwrap();
    let pim = Pim::new(contacts.clone(), calendar.clone(), Names::in_memory(), ADDRESS);
    Fixture { contacts, calendar, pim }
}

fn ask(pim: &Pim, method: &str, target: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let head = Head {
        method: method.to_string(),
        target: target.to_string(),
        version: (1, 1),
        headers: headers
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect(),
    };
    pim.respond(&head, body.as_bytes())
}

fn text(response: &Response) -> String {
    String::from_utf8_lossy(&response.body).into_owned()
}

/// The text between the first `start` and the `end` after it.
fn between(text: &str, start: &str, end: &str) -> String {
    let from = text.find(start).map(|at| at + start.len()).unwrap_or_else(|| panic!("no {start} in {text}"));
    let to = text[from..].find(end).map(|at| from + at).unwrap_or_else(|| panic!("no {end} in {text}"));
    text[from..to].to_string()
}

fn stored(drive: &MemoryDrive, id: &str) -> Event {
    let bytes = drive.get(&event::object_key(id)).unwrap();
    event::from_json(&String::from_utf8(bytes).unwrap()).unwrap()
}

#[test]
fn a_calendar_program_finds_the_principal_and_both_homes_from_the_well_known_address() {
    let f = fixture();
    let moved = ask(&f.pim, "PROPFIND", "/.well-known/caldav", &[("Depth", "0")], "");
    assert_eq!(moved.status.0, 301);
    assert_eq!(moved.header("Location"), Some("/"));
    assert_eq!(ask(&f.pim, "GET", "/.well-known/carddav", &[], "").status.0, 301);
    let root = text(&ask(&f.pim, "PROPFIND", "/", &[("Depth", "0")], PRINCIPAL_PROPS));
    assert!(
        root.contains("<D:current-user-principal><D:href>/principal/</D:href></D:current-user-principal>"),
        "{root}"
    );
    let principal = text(&ask(&f.pim, "PROPFIND", "/principal/", &[("Depth", "0")], PRINCIPAL_PROPS));
    for wanted in [
        "<D:resourcetype><D:collection/><D:principal/></D:resourcetype>",
        "<C:calendar-home-set><D:href>/calendars/</D:href></C:calendar-home-set>",
        "<CR:addressbook-home-set><D:href>/addressbooks/</D:href></CR:addressbook-home-set>",
        "<C:calendar-user-address-set><D:href>mailto:ada@example.org</D:href></C:calendar-user-address-set>",
        "<D:displayname>ada@example.org</D:displayname>",
        // What it does not have is not found, in its own namespace.
        "<x:schedule-inbox-URL xmlns:x=\"urn:ietf:params:xml:ns:caldav\"/>",
    ] {
        assert!(principal.contains(wanted), "{wanted}: {principal}");
    }
    let options = ask(&f.pim, "OPTIONS", "/", &[], "");
    assert!(
        options
            .header("DAV")
            .is_some_and(|dav| dav.contains("calendar-access") && dav.contains("addressbook")),
        "{options:?}"
    );
    let homes = text(&ask(&f.pim, "PROPFIND", "/", &[("Depth", "1")], ""));
    for href in ["/principal/", "/calendars/", "/addressbooks/"] {
        assert!(homes.contains(&format!("<D:href>{href}</D:href>")), "{href}: {homes}");
    }
}

#[test]
fn contacts_are_azcontacts_files_served_and_written_as_they_are() {
    let f = fixture();
    let listing = text(&ask(&f.pim, "PROPFIND", "/addressbooks/contacts/", &[("Depth", "1")], BOOK_PROPS));
    assert!(listing.contains("<D:resourcetype><D:collection/><CR:addressbook/></D:resourcetype>"), "{listing}");
    assert!(listing.contains(&format!("<D:href>/addressbooks/contacts/{CARD}.vcf</D:href>")), "{listing}");
    assert!(!listing.contains("readme") && !listing.contains("old/"), "{listing}");
    let ctag = between(&listing, "<CS:getctag>", "</CS:getctag>");
    let get = ask(
        &f.pim,
        "GET",
        &format!("/addressbooks/contacts/{CARD}.vcf"),
        &[("Accept", "text/vcard; version=4.0")],
        "",
    );
    assert_eq!(get.status, Status::OK);
    assert_eq!(get.body, CARD_TEXT.as_bytes(), "a 4.0 file asked for as 4.0: byte for byte");
    assert_eq!(get.header("Content-Type"), Some(cards::CONTENT_TYPE));
    assert!(get.header("ETag").is_some());

    // A program's vCard 3.0, kept as it came. The file says beside it what it was made from, for the merge of
    // the apps on other devices; no program sees that line.
    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ABCDEF-1234\r\nFN:Ada Lovelace\r\nEND:VCARD\r\n";
    let href = "/addressbooks/contacts/ABCDEF-1234.vcf";
    let made = ask(&f.pim, "PUT", href, &[("If-None-Match", "*")], card);
    assert_eq!(made.status, Status::CREATED, "{}", text(&made));
    let etag = made.header("ETag").expect("kept as it came: its version").to_string();
    let file = f.contacts.get("contacts/ABCDEF-1234.vcf").unwrap();
    assert_eq!(lineage::text_of(&file), card.as_bytes());
    assert_eq!(ask(&f.pim, "GET", href, &[], "").body, card.as_bytes());
    assert_eq!(
        ask(&f.pim, "PUT", href, &[("If-None-Match", "*")], card).status,
        Status::PRECONDITION_FAILED,
        "a new card's name is taken"
    );
    let changed = card.replace("Ada Lovelace", "Ada King");
    assert_eq!(ask(&f.pim, "PUT", href, &[("If-Match", "\"stale\"")], &changed).status, Status::PRECONDITION_FAILED);
    assert_eq!(ask(&f.pim, "PUT", href, &[("If-Match", etag.as_str())], &changed).status, Status::NO_CONTENT);
    let next = f.contacts.get("contacts/ABCDEF-1234.vcf").unwrap();
    let (was, is) = (lineage::version_of(&file), lineage::version_of(&next));
    assert_eq!(lineage::relate(&is, &was), lineage::Relation::Newer);

    let multiget = format!(
        "<?xml version=\"1.0\"?><CR:addressbook-multiget xmlns:D=\"DAV:\" xmlns:CR=\"urn:ietf:params:xml:ns:carddav\">\
         <D:prop><D:getetag/><CR:address-data/></D:prop><D:href>{href}</D:href>\
         <D:href>/addressbooks/contacts/{CARD}.vcf</D:href><D:href>/addressbooks/contacts/nobody.vcf</D:href>\
         </CR:addressbook-multiget>"
    );
    let report = ask(&f.pim, "REPORT", "/addressbooks/contacts/", &[("Depth", "1")], &multiget);
    assert_eq!(report.status, Status::MULTI_STATUS);
    let report = text(&report);
    assert!(report.contains("FN:Ada King") && report.contains("FN:Grace Hopper"), "{report}");
    assert!(
        report.contains(
            "<D:response><D:href>/addressbooks/contacts/nobody.vcf</D:href><D:status>HTTP/1.1 404 Not Found</D:status>"
        ),
        "{report}"
    );
    let after = text(&ask(&f.pim, "PROPFIND", "/addressbooks/contacts/", &[("Depth", "0")], BOOK_PROPS));
    assert_ne!(between(&after, "<CS:getctag>", "</CS:getctag>"), ctag, "a change shows in the CTag");
    let query = "<CR:addressbook-query xmlns:D=\"DAV:\" xmlns:CR=\"urn:ietf:params:xml:ns:carddav\">\
         <D:prop><D:getetag/></D:prop></CR:addressbook-query>";
    let every = text(&ask(&f.pim, "REPORT", "/addressbooks/contacts/", &[("Depth", "1")], query));
    assert_eq!(every.matches("<D:response>").count(), 2, "{every}");

    let refused = ask(&f.pim, "PUT", "/addressbooks/contacts/x.vcf", &[], "hello");
    assert_eq!(refused.status, Status::FORBIDDEN);
    assert!(text(&refused).contains("<CR:valid-address-data/>"));
    let current = ask(&f.pim, "GET", href, &[], "").header("ETag").unwrap().to_string();
    assert_eq!(ask(&f.pim, "DELETE", href, &[("If-Match", "\"stale\"")], "").status, Status::PRECONDITION_FAILED);
    assert_eq!(ask(&f.pim, "DELETE", href, &[("If-Match", current.as_str())], "").status, Status::NO_CONTENT);
    assert!(f.contacts.head("contacts/ABCDEF-1234.vcf").is_err());
    assert_eq!(ask(&f.pim, "GET", href, &[], "").status, Status::NOT_FOUND);
}

/// AzContacts writes vCard 4.0; Apple's Contacts reads 3.0. A card is served in 3.0 unless the
/// program asks for 4.0 (`Accept`, or address-data's `version` in a REPORT), written by
/// AzContacts' own model (azlin-contacts-core) with the file's UID; a 3.0 card a program put is
/// served as it came.
#[test]
fn a_vcard_4_file_is_served_as_3_0_unless_the_program_asks_for_4_0() {
    let f = fixture();
    let href = format!("/addressbooks/contacts/{CARD}.vcf");
    let plain = ask(&f.pim, "GET", &href, &[], "");
    assert_eq!(plain.status, Status::OK);
    let plain = text(&plain);
    assert!(plain.contains("VERSION:3.0") && !plain.contains("VERSION:4.0"), "{plain}");
    assert!(plain.contains("FN:Grace Hopper") && plain.contains("grace@example.org"), "{plain}");
    assert!(plain.contains(&format!("UID:{CARD}")), "{plain}");
    let four = ask(&f.pim, "GET", &href, &[("Accept", "text/vcard; version=4.0")], "");
    assert_eq!(four.body, CARD_TEXT.as_bytes(), "as the file is");

    let multiget = |version: &str| {
        format!(
            "<CR:addressbook-multiget xmlns:D=\"DAV:\" xmlns:CR=\"urn:ietf:params:xml:ns:carddav\">\
             <D:prop><D:getetag/><CR:address-data content-type=\"text/vcard\" version=\"{version}\"/></D:prop>\
             <D:href>{href}</D:href></CR:addressbook-multiget>"
        )
    };
    let three = text(&ask(&f.pim, "REPORT", "/addressbooks/contacts/", &[], &multiget("3.0")));
    assert!(three.contains("VERSION:3.0") && three.contains("FN:Grace Hopper"), "{three}");
    let four = text(&ask(&f.pim, "REPORT", "/addressbooks/contacts/", &[], &multiget("4.0")));
    assert!(four.contains("VERSION:4.0"), "{four}");

    let apple = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:A1B2-C3\r\nFN:Ada Lovelace\r\nEND:VCARD\r\n";
    assert_eq!(ask(&f.pim, "PUT", "/addressbooks/contacts/A1B2-C3.vcf", &[], apple).status, Status::CREATED);
    assert_eq!(ask(&f.pim, "GET", "/addressbooks/contacts/A1B2-C3.vcf", &[], "").body, apple.as_bytes());
}

#[test]
fn a_card_name_that_cannot_be_a_file_name_is_kept_and_found_again() {
    let dir = azul_storage::testing::TempDir::new("pim-names");
    let contacts = Arc::new(MemoryDrive::new());
    let calendar = Arc::new(MemoryDrive::new());
    let path = dir.0.join(NAMES_FILE);
    let pim = Pim::new(contacts.clone(), calendar.clone(), Names::in_file(path.clone()), ADDRESS);
    let href = "/addressbooks/contacts/grace%40navy.vcf";
    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Grace\r\nEND:VCARD\r\n";
    assert_eq!(ask(&pim, "PUT", href, &[], card).status, Status::CREATED);
    let files = azul_storage::ops::list_all(&*contacts, "contacts/").unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    let uid = cards::uid_of_key(&files[0].key).expect("a file AzContacts reads");
    let listing = text(&ask(&pim, "PROPFIND", "/addressbooks/contacts/", &[("Depth", "1")], ""));
    assert!(listing.contains(&format!("<D:href>{href}</D:href>")), "{listing}");
    assert!(!listing.contains(&uid), "the program sees its own name: {listing}");

    // The name outlives the bridge.
    let again = Pim::new(contacts.clone(), calendar, Names::in_file(path), ADDRESS);
    assert_eq!(ask(&again, "GET", href, &[], "").body, card.as_bytes());
    assert_eq!(ask(&again, "DELETE", href, &[], "").status, Status::NO_CONTENT);
    assert!(azul_storage::ops::list_all(&*contacts, "contacts/").unwrap().is_empty());
    assert_eq!(again.names.id_of(Kind::Contact, "grace@navy"), None);
}

#[test]
fn events_are_azcalendar_files_served_as_its_icalendar_export() {
    let f = fixture();
    let home = text(&ask(&f.pim, "PROPFIND", "/calendars/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(home.contains("<D:href>/calendars/default/</D:href>"), "{home}");
    assert!(home.contains(&format!("<D:href>/calendars/{WORK}/</D:href>")), "{home}");
    for wanted in [
        "<D:displayname>Calendar</D:displayname>",
        "<D:displayname>Work</D:displayname>",
        "<D:resourcetype><D:collection/><C:calendar/></D:resourcetype>",
        "<A:calendar-color>#3A8A3AFF</A:calendar-color>",
        "<C:supported-calendar-component-set><C:comp name=\"VEVENT\"/></C:supported-calendar-component-set>",
        "<D:privilege><D:write/></D:privilege>",
        "<CS:getctag>",
    ] {
        assert!(home.contains(wanted), "{wanted}: {home}");
    }
    let default = text(&ask(&f.pim, "PROPFIND", "/calendars/default/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(default.contains(&format!("<D:href>/calendars/default/{EVENT}.ics</D:href>")), "{default}");
    assert!(!default.contains(WORK_EVENT), "Work's event is in Work: {default}");

    let get = ask(&f.pim, "GET", &format!("/calendars/default/{EVENT}.ics"), &[], "");
    assert_eq!(get.status, Status::OK);
    assert_eq!(get.header("Content-Type"), Some(events::CONTENT_TYPE));
    assert!(get.header("ETag").is_some());
    let ics = text(&get);
    for wanted in [
        format!("UID:{EVENT}@azcalendar"),
        String::from("SUMMARY:Standup"),
        String::from("DTSTART:20261001T090000"),
        String::from("X-WR-CALNAME:Calendar"),
    ] {
        assert!(ics.contains(&wanted), "{wanted}: {ics}");
    }
    assert!(!ics.contains("METHOD:"), "a calendar's resource has no METHOD: {ics}");
    assert_eq!(
        ask(&f.pim, "GET", &format!("/calendars/default/{WORK_EVENT}.ics"), &[], "").status,
        Status::NOT_FOUND
    );
    assert_eq!(ask(&f.pim, "GET", &format!("/calendars/{WORK}/{WORK_EVENT}.ics"), &[], "").status, Status::OK);

    let multiget = format!(
        "<C:calendar-multiget xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:prop><D:getetag/>\
         <C:calendar-data/></D:prop><D:href>/calendars/default/{EVENT}.ics</D:href>\
         <D:href>/calendars/default/{WORK_EVENT}.ics</D:href></C:calendar-multiget>"
    );
    let report = text(&ask(&f.pim, "REPORT", "/calendars/default/", &[("Depth", "1")], &multiget));
    assert!(report.contains("<C:calendar-data>") && report.contains("SUMMARY:Standup"), "{report}");
    assert!(
        report.contains(&format!(
            "<D:href>/calendars/default/{WORK_EVENT}.ics</D:href><D:status>HTTP/1.1 404 Not Found</D:status>"
        )),
        "{report}"
    );
    let query = |component: &str, start: &str, end: &str| {
        format!(
            "<C:calendar-query xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:prop><D:getetag/></D:prop>\
             <C:filter><C:comp-filter name=\"VCALENDAR\"><C:comp-filter name=\"{component}\">\
             <C:time-range start=\"{start}\" end=\"{end}\"/></C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"
        )
    };
    let found = |body: String| {
        text(&ask(&f.pim, "REPORT", "/calendars/default/", &[("Depth", "1")], &body))
            .matches("<D:response>")
            .count()
    };
    assert_eq!(found(query("VEVENT", "20260928T000000Z", "20261005T000000Z")), 1);
    assert_eq!(found(query("VEVENT", "20261101T000000Z", "20261201T000000Z")), 0, "outside the range");
    assert_eq!(found(query("VTODO", "20260928T000000Z", "20261005T000000Z")), 0, "events only");
}

#[test]
fn a_calendar_program_puts_changes_and_deletes_an_event_under_its_own_name() {
    let f = fixture();
    let href = "/calendars/default/9F3E2B1A-UPPER.ics";
    let made = ask(&f.pim, "PUT", href, &[("If-None-Match", "*"), ("Content-Type", "text/calendar")], DENTIST);
    assert_eq!(made.status, Status::CREATED, "{}", text(&made));
    assert_eq!(made.header("ETag"), None, "the file is AzCalendar's: the program fetches what it became");
    let id = f
        .pim
        .names
        .id_of(Kind::Event, "9F3E2B1A-UPPER")
        .expect("the program's name is kept");
    assert!(event::is_event_id(&id), "{id}");
    let dentist = stored(&f.calendar, &id);
    assert_eq!(
        (dentist.title.as_str(), dentist.uid.as_str(), dentist.calendar.as_str()),
        ("Dentist", "dentist@thunderbird", "")
    );
    assert_eq!((dentist.date, dentist.start, dentist.end), (day(2026, 10, 2), at(10, 0), at(11, 0)));
    let listing = text(&ask(&f.pim, "PROPFIND", "/calendars/default/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(listing.contains(&format!("<D:href>{href}</D:href>")), "{listing}");
    assert!(!listing.contains(&id), "the program sees its own name: {listing}");
    let get = ask(&f.pim, "GET", href, &[], "");
    assert!(text(&get).contains("UID:dentist@thunderbird"));
    let etag = get.header("ETag").unwrap().to_string();

    let later = DENTIST.replace("SUMMARY:Dentist", "SUMMARY:Dentist (moved)");
    assert_eq!(ask(&f.pim, "PUT", href, &[("If-Match", "\"stale\"")], &later).status, Status::PRECONDITION_FAILED);
    assert_eq!(ask(&f.pim, "PUT", href, &[("If-Match", etag.as_str())], &later).status, Status::NO_CONTENT);
    assert_eq!(stored(&f.calendar, &id).title, "Dentist (moved)");
    assert_eq!(
        ask(&f.pim, "PUT", "/calendars/9d4c1f3a-0000-4000-8000-000000000000/x.ics", &[], DENTIST).status,
        Status::CONFLICT,
        "no such calendar"
    );
    let refused = ask(&f.pim, "PUT", "/calendars/default/y.ics", &[], "not a calendar");
    assert_eq!(refused.status, Status::FORBIDDEN);
    assert!(text(&refused).contains("<C:valid-calendar-data/>"));

    assert_eq!(ask(&f.pim, "DELETE", href, &[], "").status, Status::NO_CONTENT);
    assert!(f.calendar.head(&event::object_key(&id)).is_err());
    assert_eq!(f.pim.names.id_of(Kind::Event, "9F3E2B1A-UPPER"), None);
}

#[test]
fn an_occurrence_a_program_moved_is_an_event_of_its_own_that_sending_again_replaces() {
    let f = fixture();
    let href = "/calendars/default/yoga.ics";
    assert_eq!(ask(&f.pim, "PUT", href, &[], WEEKLY).status, Status::CREATED);
    let yoga = || -> Vec<Event> {
        event::load(&*f.calendar)
            .0
            .into_iter()
            .filter(|e| e.uid.starts_with("yoga@apple"))
            .collect()
    };
    let first = yoga();
    assert_eq!(first.len(), 2, "{first:?}");
    let master = first.iter().find(|e| e.uid == "yoga@apple").expect("the weekly event");
    assert_eq!(master.except, vec![day(2026, 10, 8)]);
    let friday = first
        .iter()
        .find(|e| e.uid == "yoga@apple#20261008")
        .expect("the moved occurrence, as AzCalendar's File > Open makes it");
    assert_eq!((friday.date, friday.title.as_str()), (day(2026, 10, 9), "Yoga (Friday)"));
    assert_eq!(ask(&f.pim, "PUT", href, &[], WEEKLY).status, Status::NO_CONTENT);
    assert_eq!(yoga().len(), 2, "sending it again replaces the moved occurrence");
    assert_eq!(ask(&f.pim, "DELETE", href, &[], "").status, Status::NO_CONTENT);
    assert!(yoga().is_empty(), "the moved occurrence goes with its event");
}

#[test]
fn the_meeting_azcalendar_registered_survives_a_programs_edit() {
    let f = fixture();
    let meeting = Meeting {
        link: format!("azlin://meet/{ROOM}"),
        server: String::from("https://meet.example.com"),
        code: String::from("482913"),
        expires: String::from("2026-10-06T12:00:00Z"),
        starts_at: String::new(),
        ends_at: String::new(),
        pending: false,
    };
    let call = Event::create(MEETING_EVENT, "Planning", day(2026, 10, 5), at(11, 0), at(12, 0), Some(meeting)).unwrap();
    f.calendar
        .put(&event::object_key(MEETING_EVENT), event::to_json(&call).as_bytes())
        .unwrap();
    let href = format!("/calendars/default/{MEETING_EVENT}.ics");
    let ics = text(&ask(&f.pim, "GET", &href, &[], ""));
    assert!(ics.contains(&format!("X-AZCAL-MEETING:azlin://meet/{ROOM}")), "{ics}");
    let edited = ics.replace("SUMMARY:Planning", "SUMMARY:Planning Q4");
    assert_eq!(ask(&f.pim, "PUT", &href, &[], &edited).status, Status::NO_CONTENT);
    let planning = stored(&f.calendar, MEETING_EVENT);
    assert_eq!(planning.title, "Planning Q4");
    assert_eq!(planning.meeting.map(|m| m.code), Some(String::from("482913")));
}

/// Apple Calendar's "New Calendar" on the account: MKCALENDAR makes an AzCalendar calendar (its
/// name, the AzCalendar colour nearest the program's), found again under the program's own path;
/// PROPPATCH renames and recolours it; events go into it.
#[test]
fn mkcalendar_makes_an_azcalendar_calendar_under_the_programs_path() {
    let f = fixture();
    let body = "<?xml version=\"1.0\"?><C:mkcalendar xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\" \
         xmlns:A=\"http://apple.com/ns/ical/\"><D:set><D:prop><D:displayname>Holidays</D:displayname>\
         <A:calendar-color>#C4691AFF</A:calendar-color></D:prop></D:set></C:mkcalendar>";
    let made = ask(&f.pim, "MKCALENDAR", "/calendars/7D3A51C2-HOLIDAYS/", &[], body);
    assert_eq!(made.status, Status::CREATED, "{}", text(&made));
    let all = calendars::load(&*f.calendar);
    let holidays = all
        .iter()
        .find(|c| c.name == "Holidays")
        .expect("a calendar file AzCalendar reads")
        .clone();
    assert_eq!(holidays.colour, Colour::Orange, "the colour nearest #C4691A");
    let home = text(&ask(&f.pim, "PROPFIND", "/calendars/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(home.contains("<D:href>/calendars/7D3A51C2-HOLIDAYS/</D:href>"), "{home}");
    assert!(!home.contains(&format!("/calendars/{}/", holidays.id)), "{home}");
    assert_eq!(
        ask(&f.pim, "MKCALENDAR", "/calendars/7D3A51C2-HOLIDAYS/", &[], body).status,
        Status::METHOD_NOT_ALLOWED
    );

    assert_eq!(ask(&f.pim, "PUT", "/calendars/7D3A51C2-HOLIDAYS/beach.ics", &[], DENTIST).status, Status::CREATED);
    let id = f.pim.names.id_of(Kind::Event, "beach").expect("the program's name");
    assert_eq!(stored(&f.calendar, &id).calendar, holidays.id);

    let patch = "<D:propertyupdate xmlns:D=\"DAV:\" xmlns:A=\"http://apple.com/ns/ical/\"><D:set><D:prop>\
         <D:displayname>Vacation</D:displayname><A:calendar-color>#3A8A3AFF</A:calendar-color>\
         </D:prop></D:set></D:propertyupdate>";
    let patched = text(&ask(&f.pim, "PROPPATCH", "/calendars/7D3A51C2-HOLIDAYS/", &[], patch));
    assert!(patched.contains("HTTP/1.1 200 OK") && !patched.contains("403"), "{patched}");
    let renamed = calendars::load(&*f.calendar)
        .into_iter()
        .find(|c| c.id == holidays.id)
        .expect("the same calendar");
    assert_eq!((renamed.name.as_str(), renamed.colour), ("Vacation", Colour::Green));
}

/// RFC 6578: a program keeps a sync token and asks what changed since: the members that are new
/// or changed (with the properties it asks for) and the ones that went (404), and a new token; a
/// token the bridge does not know (from before a restart) sends it back to a full listing.
#[test]
fn sync_collection_gives_what_changed_and_what_went_since_a_token() {
    let f = fixture();
    let sync = |token: &str| {
        format!(
            "<D:sync-collection xmlns:D=\"DAV:\"><D:sync-token>{token}</D:sync-token>\
             <D:sync-level>1</D:sync-level><D:prop><D:getetag/></D:prop></D:sync-collection>"
        )
    };
    let book = "/addressbooks/contacts/";
    let first = text(&ask(&f.pim, "REPORT", book, &[], &sync("")));
    assert!(first.contains(&format!("<D:href>/addressbooks/contacts/{CARD}.vcf</D:href>")), "{first}");
    let token = between(&first, "<D:sync-token>", "</D:sync-token>");
    let again = text(&ask(&f.pim, "REPORT", book, &[], &sync(&token)));
    assert_eq!(again.matches("<D:response>").count(), 0, "nothing changed: {again}");

    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:new-card\r\nFN:Ada Lovelace\r\nEND:VCARD\r\n";
    assert_eq!(ask(&f.pim, "PUT", "/addressbooks/contacts/new-card.vcf", &[], card).status, Status::CREATED);
    assert_eq!(
        ask(&f.pim, "DELETE", &format!("/addressbooks/contacts/{CARD}.vcf"), &[], "").status,
        Status::NO_CONTENT
    );
    let changes = text(&ask(&f.pim, "REPORT", book, &[], &sync(&token)));
    assert!(
        changes.contains("<D:href>/addressbooks/contacts/new-card.vcf</D:href>") && changes.contains("<D:getetag>"),
        "{changes}"
    );
    assert!(
        changes.contains(&format!(
            "<D:href>/addressbooks/contacts/{CARD}.vcf</D:href><D:status>HTTP/1.1 404 Not Found</D:status>"
        )),
        "{changes}"
    );
    assert_ne!(between(&changes, "<D:sync-token>", "</D:sync-token>"), token);

    let unknown = ask(&f.pim, "REPORT", book, &[], &sync("http://azlin-bridge.localhost/sync/unknown"));
    assert_eq!(unknown.status, Status::FORBIDDEN);
    assert!(text(&unknown).contains("<D:valid-sync-token/>"));

    // A calendar too, its token read as a property.
    let props = text(&ask(
        &f.pim,
        "PROPFIND",
        "/calendars/default/",
        &[("Depth", "0")],
        "<D:propfind xmlns:D=\"DAV:\"><D:prop><D:sync-token/><D:supported-report-set/></D:prop></D:propfind>",
    ));
    assert!(props.contains("<D:sync-collection/>"), "{props}");
    let calendar_token = between(&props, "<D:sync-token>", "</D:sync-token>");
    assert_eq!(ask(&f.pim, "PUT", "/calendars/default/dentist.ics", &[], DENTIST).status, Status::CREATED);
    let calendar = text(&ask(&f.pim, "REPORT", "/calendars/default/", &[], &sync(&calendar_token)));
    assert!(calendar.contains("<D:href>/calendars/default/dentist.ics</D:href>"), "{calendar}");
    assert_eq!(calendar.matches("<D:response>").count(), 1, "only what changed: {calendar}");
}

/// A list of AzTasks and a task of it.
const LIST: &str = "6c5b4a39-2817-4f06-9e5d-4c3b2a190807";
const TASK: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";

fn vtodo(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Apple Inc.//Reminders//EN\r\nBEGIN:VTODO\r\n{lines}END:VTODO\r\nEND:VCALENDAR\r\n")
}

/// AzTasks' lists are CalDAV to-do lists (VTODO) - what Apple Reminders and Thunderbird show: in
/// the calendar home, each task served as AzTasks' own iCalendar export, a program's to-do
/// written into the task file (what iCalendar does not carry staying: the steps, the flag), a
/// new to-do kept under the program's own name and UID, a new list made with MKCALENDAR, a to-do
/// deleted with DELETE.
#[test]
fn aztasks_lists_are_caldav_to_do_lists() {
    let f = fixture();
    let list = TaskList::new(LIST.to_string(), String::from("Home"), 1);
    f.contacts.put(&list.key(), task::list_to_json(&list).as_bytes()).unwrap();
    let made = day(2026, 10, 1).and_time(at(8, 0));
    let mut rent = Task::new(TASK.to_string(), LIST.to_string(), String::from("Pay rent"), made);
    rent.due = Some(day(2026, 10, 2));
    rent.flagged = true;
    rent.subtasks = vec![Subtask {
        id: String::from("s1"),
        title: String::from("Check the amount"),
        done: false,
    }];
    f.contacts.put(&rent.key(), task::task_to_json(&rent).as_bytes()).unwrap();

    let home = text(&ask(&f.pim, "PROPFIND", "/calendars/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(home.contains(&format!("<D:href>/calendars/tasks-{LIST}/</D:href>")), "{home}");
    assert!(home.contains("<D:displayname>Home</D:displayname>"), "{home}");
    assert!(home.contains("<C:comp name=\"VTODO\"/>"), "{home}");
    let listing = text(&ask(&f.pim, "PROPFIND", &format!("/calendars/tasks-{LIST}/"), &[("Depth", "1")], ""));
    assert!(listing.contains(&format!("<D:href>/calendars/tasks-{LIST}/{TASK}.ics</D:href>")), "{listing}");
    let href = format!("/calendars/tasks-{LIST}/{TASK}.ics");
    let served = text(&ask(&f.pim, "GET", &href, &[], ""));
    for wanted in ["BEGIN:VTODO", "SUMMARY:Pay rent", "DUE;VALUE=DATE:20261002"] {
        assert!(served.contains(wanted), "{wanted}: {served}");
    }
    assert!(served.contains(&format!("UID:{TASK}")), "{served}");

    // Apple Reminders ticks it off and renames it.
    let done = vtodo(&format!(
        "UID:{TASK}\r\nSUMMARY:Pay the rent\r\nDUE;VALUE=DATE:20261002\r\nSTATUS:COMPLETED\r\n\
         COMPLETED:20261002T090000Z\r\n"
    ));
    assert_eq!(ask(&f.pim, "PUT", &href, &[], &done).status, Status::NO_CONTENT);
    let bytes = f.contacts.get(&task::task_key(LIST, TASK)).unwrap();
    let stored = task::task_from_json(&String::from_utf8(bytes).unwrap()).unwrap();
    assert_eq!(stored.title, "Pay the rent");
    assert!(stored.completed.is_some(), "done");
    assert!(stored.flagged && stored.subtasks.len() == 1, "the flag and the steps stay: {stored:?}");

    // A new reminder under the program's own name and UID.
    let plumber = vtodo("UID:C0FFEE-REMINDER\r\nSUMMARY:Call the plumber\r\n");
    let plumber_href = format!("/calendars/tasks-{LIST}/C0FFEE-REMINDER.ics");
    assert_eq!(ask(&f.pim, "PUT", &plumber_href, &[], &plumber).status, Status::CREATED);
    let id = f.pim.names.id_of(Kind::Todo, "C0FFEE-REMINDER").expect("the program's name");
    assert!(task::is_id(&id), "{id}");
    let again = text(&ask(&f.pim, "GET", &plumber_href, &[], ""));
    assert!(again.contains("UID:C0FFEE-REMINDER") && again.contains("SUMMARY:Call the plumber"), "{again}");

    let query = |component: &str| {
        format!(
            "<C:calendar-query xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:prop><D:getetag/></D:prop>\
             <C:filter><C:comp-filter name=\"VCALENDAR\"><C:comp-filter name=\"{component}\"/></C:comp-filter>\
             </C:filter></C:calendar-query>"
        )
    };
    let list_href = format!("/calendars/tasks-{LIST}/");
    let todos = text(&ask(&f.pim, "REPORT", &list_href, &[("Depth", "1")], &query("VTODO")));
    assert_eq!(todos.matches("<D:response>").count(), 2, "{todos}");
    let events = text(&ask(&f.pim, "REPORT", &list_href, &[("Depth", "1")], &query("VEVENT")));
    assert_eq!(events.matches("<D:response>").count(), 0, "{events}");

    // Apple Reminders' "Add List": MKCALENDAR for to-dos only.
    let mk = "<C:mkcalendar xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:set><D:prop>\
         <D:displayname>Groceries</D:displayname><C:supported-calendar-component-set><C:comp name=\"VTODO\"/>\
         </C:supported-calendar-component-set></D:prop></D:set></C:mkcalendar>";
    assert_eq!(ask(&f.pim, "MKCALENDAR", "/calendars/9A8B-GROCERIES/", &[], mk).status, Status::CREATED);
    let lists = task_store::load_all(&*f.contacts).unwrap().lists;
    assert!(lists.iter().any(|l| l.name == "Groceries"), "{lists:?}");
    assert!(calendars::load(&*f.calendar).iter().all(|c| c.name != "Groceries"), "a list, not a calendar");
    let home = text(&ask(&f.pim, "PROPFIND", "/calendars/", &[("Depth", "1")], CALENDAR_PROPS));
    assert!(home.contains("<D:href>/calendars/9A8B-GROCERIES/</D:href>"), "{home}");

    assert_eq!(ask(&f.pim, "DELETE", &plumber_href, &[], "").status, Status::NO_CONTENT);
    assert!(f.contacts.head(&task::task_key(LIST, &id)).is_err());
}

#[test]
fn what_the_bridge_does_not_do_is_refused_plainly() {
    let f = fixture();
    let busy = "<C:free-busy-query xmlns:C=\"urn:ietf:params:xml:ns:caldav\"/>";
    let refused = ask(&f.pim, "REPORT", "/calendars/default/", &[], busy);
    assert_eq!(refused.status, Status::FORBIDDEN);
    assert!(text(&refused).contains("<D:supported-report/>"));
    // A property no calendar keeps (a dead one) is refused; the name and the colour are not.
    let patch = "<D:propertyupdate xmlns:D=\"DAV:\" xmlns:Z=\"urn:example:dead\"><D:set><D:prop>\
         <Z:note>kept nowhere</Z:note></D:prop></D:set></D:propertyupdate>";
    let patched = text(&ask(&f.pim, "PROPPATCH", "/calendars/default/", &[], patch));
    assert!(
        patched.contains("<x:note xmlns:x=\"urn:example:dead\"/>") && patched.contains("403 Forbidden"),
        "{patched}"
    );
    assert_eq!(
        ask(&f.pim, "MKCALENDAR", "/calendars/default/", &[], "").status,
        Status::METHOD_NOT_ALLOWED,
        "a calendar is there"
    );
    assert_eq!(ask(&f.pim, "MKCOL", "/addressbooks/second/", &[], "").status, Status::FORBIDDEN);
    assert_eq!(ask(&f.pim, "PROPFIND", "/calendars/", &[], "").status, Status::FORBIDDEN, "no Depth is infinity");
    assert_eq!(ask(&f.pim, "PROPFIND", "/elsewhere/", &[("Depth", "0")], "").status, Status::NOT_FOUND);
    assert_eq!(ask(&f.pim, "DELETE", "/calendars/default/", &[], "").status, Status::FORBIDDEN);
    assert_eq!(place_of("/calendars/../principal/"), Err(Status::BAD_REQUEST));
    assert_eq!(
        place_of(&format!("/addressbooks/contacts/{}.vcf", "a".repeat(300))),
        Err(Status::URI_TOO_LONG)
    );
    assert_eq!(place_of("/addressbooks/contacts/.vcf"), Ok(None));
    assert_eq!(
        place_of("/calendars/default/x.ics"),
        Ok(Some(Place::Event(String::from("default"), String::from("x"))))
    );
}

// ==== X-DELTA-SYNC4-21: an old file that cannot be read is no empty one ====

/// A drive in memory whose reads of the keys in `keys` fail (a drive that did not answer); every
/// other call is the drive's own.
struct Unreadable {
    inner: Arc<MemoryDrive>,
    keys: std::sync::Mutex<Vec<String>>,
}

impl Unreadable {
    fn over(inner: &Arc<MemoryDrive>) -> Arc<Unreadable> {
        Arc::new(Unreadable {
            inner: inner.clone(),
            keys: std::sync::Mutex::new(Vec::new()),
        })
    }
}

impl Drive for Unreadable {
    fn list(
        &self,
        request: &azul_storage::ListRequest,
    ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
        self.inner.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
        if self.keys.lock().unwrap().iter().any(|k| k == key) {
            return Err(azul_storage::DriveError::Transport(String::from(
                "the drive did not answer",
            )));
        }
        self.inner.get(key)
    }
    fn get_range(
        &self,
        key: &str,
        range: azul_storage::ByteRange,
    ) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.inner.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
        self.inner.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
        self.inner.delete(key)
    }
    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
        self.inner.head(key)
    }
}

/// RED on the code before: the task there was could not be read, the program's text was written
/// over it and its steps, flag and reminder were gone.
#[test]
fn x_delta_sync4_21_a_to_do_whose_old_file_cannot_be_read_is_not_written_over() {
    let contacts = Arc::new(MemoryDrive::new());
    contacts.set_now(1_790_843_400);
    let calendar = Arc::new(MemoryDrive::new());
    let list = TaskList::new(LIST.to_string(), String::from("Home"), 1);
    contacts
        .put(&list.key(), task::list_to_json(&list).as_bytes())
        .unwrap();
    let made = day(2026, 10, 1).and_time(at(8, 0));
    let mut rent = Task::new(
        TASK.to_string(),
        LIST.to_string(),
        String::from("Pay rent"),
        made,
    );
    rent.flagged = true;
    rent.touch(made.and_utc());
    rent.subtasks = vec![Subtask {
        id: String::from("s1"),
        title: String::from("Check the amount"),
        done: false,
    }];
    let before = task::task_to_json(&rent);
    contacts.put(&rent.key(), before.as_bytes()).unwrap();
    let flaky = Unreadable::over(&contacts);
    flaky.keys.lock().unwrap().push(rent.key());
    let pim = Pim::new(flaky.clone(), calendar, Names::in_memory(), ADDRESS);
    let href = format!("/calendars/tasks-{LIST}/{TASK}.ics");
    let done = vtodo(&format!("UID:{TASK}\r\nSUMMARY:Pay the rent\r\n"));
    let answer = ask(&pim, "PUT", &href, &[], &done);
    assert_eq!(answer.status, Status::BAD_GATEWAY, "{}", text(&answer));
    assert_eq!(
        contacts.get(&rent.key()).unwrap(),
        before.as_bytes(),
        "the task is as it was"
    );
    // The drive answers again: the same PUT goes through and the steps and the flag stay.
    flaky.keys.lock().unwrap().clear();
    assert_eq!(
        ask(&pim, "PUT", &href, &[], &done).status,
        Status::NO_CONTENT
    );
    let stored =
        task::task_from_json(&String::from_utf8(contacts.get(&rent.key()).unwrap()).unwrap())
            .unwrap();
    assert_eq!(stored.title, "Pay the rent");
    assert!(stored.flagged && stored.subtasks.len() == 1, "{stored:?}");
    assert!(stored.changed > rent.changed, "the program's change is the newer one: {stored:?}");
}

/// The same for an event: its file stops answering, the program's save is refused, nothing is
/// written.
#[test]
fn x_delta_sync4_21_an_event_whose_old_file_cannot_be_read_is_not_written_over() {
    let contacts = Arc::new(MemoryDrive::new());
    let calendar = Arc::new(MemoryDrive::new());
    calendar.set_now(1_790_843_400);
    let flaky = Unreadable::over(&calendar);
    let pim = Pim::new(contacts, flaky.clone(), Names::in_memory(), ADDRESS);
    let href = "/calendars/default/9F3E2B1A-UPPER.ics";
    assert_eq!(
        ask(&pim, "PUT", href, &[("If-None-Match", "*")], DENTIST).status,
        Status::CREATED
    );
    let id = pim
        .names
        .id_of(Kind::Event, "9F3E2B1A-UPPER")
        .expect("the program's name is kept");
    let key = event::object_key(&id);
    let before = calendar.get(&key).unwrap();
    // The event's file stops answering; the program saves a change.
    flaky.keys.lock().unwrap().push(key.clone());
    let later = DENTIST.replace("SUMMARY:Dentist", "SUMMARY:Dentist (moved)");
    let answer = ask(&pim, "PUT", href, &[], &later);
    assert_eq!(answer.status, Status::BAD_GATEWAY, "{}", text(&answer));
    assert_eq!(
        calendar.get(&key).unwrap(),
        before,
        "the event is as it was"
    );
    flaky.keys.lock().unwrap().clear();
    assert_eq!(
        ask(&pim, "PUT", href, &[], &later).status,
        Status::NO_CONTENT
    );
    assert_ne!(calendar.get(&key).unwrap(), before);
}

/// X-DELTA-APPS3-9, RED on the code before: the list's own file could not be read (the drive did
/// not answer), so the list was made up as an unnamed one with the next order, and the program's
/// PROPPATCH wrote that over the real file - its name, colour and order gone; the "a list is
/// there" refusal of MKCALENDAR did not fire either. Now a failed read ends the call, nothing is
/// written, and the drive answering again lets the same PROPPATCH keep the colour and the order.
#[test]
fn x_delta_apps3_9_a_task_list_whose_file_cannot_be_read_is_not_rebuilt_and_not_written_over() {
    let contacts = Arc::new(MemoryDrive::new());
    contacts.set_now(1_790_843_400);
    let calendar = Arc::new(MemoryDrive::new());
    let mut list = TaskList::new(LIST.to_string(), String::from("Home"), 7);
    list.color = task::ListColor::Green;
    let before = task::list_to_json(&list);
    contacts.put(&list.key(), before.as_bytes()).unwrap();
    let made = day(2026, 10, 1).and_time(at(8, 0));
    let rent = Task::new(
        TASK.to_string(),
        LIST.to_string(),
        String::from("Pay rent"),
        made,
    );
    contacts
        .put(&rent.key(), task::task_to_json(&rent).as_bytes())
        .unwrap();
    let flaky = Unreadable::over(&contacts);
    flaky.keys.lock().unwrap().push(list.key());
    let pim = Pim::new(flaky.clone(), calendar, Names::in_memory(), ADDRESS);
    let href = format!("/calendars/tasks-{LIST}/");
    let rename = "<D:propertyupdate xmlns:D=\"DAV:\"><D:set><D:prop>\
         <D:displayname>Renamed</D:displayname></D:prop></D:set></D:propertyupdate>";
    let answer = ask(&pim, "PROPPATCH", &href, &[], rename);
    assert_eq!(answer.status, Status::BAD_GATEWAY, "{}", text(&answer));
    assert_eq!(
        contacts.get(&list.key()).unwrap(),
        before.as_bytes(),
        "the list's file is as it was"
    );
    // MKCALENDAR of the same segment: the list is not "not there".
    let mk = "<C:mkcalendar xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:set><D:prop>\
         <D:displayname>Again</D:displayname><C:supported-calendar-component-set><C:comp name=\"VTODO\"/>\
         </C:supported-calendar-component-set></D:prop></D:set></C:mkcalendar>";
    let answer = ask(&pim, "MKCALENDAR", &href, &[], mk);
    assert_eq!(answer.status, Status::BAD_GATEWAY, "{}", text(&answer));
    assert_eq!(contacts.get(&list.key()).unwrap(), before.as_bytes());
    // The calendar home lists no made-up list: the listing answers the drive's failure.
    let home = ask(
        &pim,
        "PROPFIND",
        "/calendars/",
        &[("Depth", "1")],
        CALENDAR_PROPS,
    );
    assert_eq!(home.status, Status::BAD_GATEWAY, "{}", text(&home));
    // The drive answers again: the same PROPPATCH renames the list and keeps what the file held.
    flaky.keys.lock().unwrap().clear();
    let answer = ask(&pim, "PROPPATCH", &href, &[], rename);
    assert_eq!(answer.status, Status::MULTI_STATUS, "{}", text(&answer));
    let stored =
        task::list_from_json(&String::from_utf8(contacts.get(&list.key()).unwrap()).unwrap())
            .unwrap();
    assert_eq!(stored.name, "Renamed");
    assert_eq!(
        (stored.order, stored.color),
        (7, task::ListColor::Green),
        "{stored:?}"
    );
    // A list file that is there and is no list at all is no "unnamed list" either, and no rename:
    // it is shown as it is (X-DELTA-APPS4-9) and the PROPPATCH is refused, property by property.
    contacts.put(&list.key(), b"{ not a list").unwrap();
    let answer = ask(&pim, "PROPPATCH", &href, &[], rename);
    assert_eq!(answer.status, Status::MULTI_STATUS, "{}", text(&answer));
    assert!(text(&answer).contains("403 Forbidden"), "{}", text(&answer));
    assert_eq!(
        contacts.get(&list.key()).unwrap(),
        b"{ not a list",
        "the damaged file is left for repair"
    );
}

/// X-DELTA-APPS4-9, RED on the code before: ONE `list.json` that was there and was no list of its id
/// ended `task_store` with an error, and the calendar home's PROPFIND - which lists the calendars and
/// the task lists together - answered 502 to every client, events included, until someone repaired
/// the file by hand. Now the damaged list is listed read-only under its id (named `unreadable list`,
/// its tasks served), the home answers, the good list works, and only the writes that would replace
/// the file are refused - PROPPATCH, MKCALENDAR, a PUT or a DELETE in it - with the file byte-identical
/// afterwards. (A read that FAILED stays the drive's 502: the first half of the test above.)
#[test]
fn x_delta_apps4_9_one_damaged_list_file_is_shown_read_only_and_does_not_take_the_calendar_home_down(
) {
    const BROKEN: &str = "8b7a6958-4736-4251-a0f9-e8d7c6b5a493";
    const BROKEN_TASK: &str = "2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e";
    let f = fixture();
    let made = day(2026, 10, 1).and_time(at(8, 0));
    let good = TaskList::new(LIST.to_string(), String::from("Home"), 1);
    f.contacts
        .put(&good.key(), task::list_to_json(&good).as_bytes())
        .unwrap();
    let rent = Task::new(
        TASK.to_string(),
        LIST.to_string(),
        String::from("Pay rent"),
        made,
    );
    f.contacts
        .put(&rent.key(), task::task_to_json(&rent).as_bytes())
        .unwrap();
    // The second list: its own file is no list, its task is fine.
    let damaged_file: &[u8] = b"{ not a list";
    f.contacts
        .put(&task::list_key(BROKEN), damaged_file)
        .unwrap();
    let passport = Task::new(
        BROKEN_TASK.to_string(),
        BROKEN.to_string(),
        String::from("Renew passport"),
        made,
    );
    f.contacts
        .put(&passport.key(), task::task_to_json(&passport).as_bytes())
        .unwrap();
    let keys_before = f.contacts.keys();

    // The calendar home lists everything: the events' calendars, the good list and the damaged one.
    let home = ask(
        &f.pim,
        "PROPFIND",
        "/calendars/",
        &[("Depth", "1")],
        CALENDAR_PROPS,
    );
    assert_eq!(home.status, Status::MULTI_STATUS, "{}", text(&home));
    let home = text(&home);
    for href in [
        "/calendars/default/".to_string(),
        format!("/calendars/tasks-{LIST}/"),
        format!("/calendars/tasks-{BROKEN}/"),
    ] {
        assert!(
            home.contains(&format!("<D:href>{href}</D:href>")),
            "{href}: {home}"
        );
    }
    assert!(
        home.contains("<D:displayname>Home</D:displayname>"),
        "{home}"
    );
    assert!(
        home.contains("<D:displayname>unreadable list</D:displayname>"),
        "{home}"
    );
    // Its task is served, read-only.
    let broken = format!("/calendars/tasks-{BROKEN}/");
    let listing = text(&ask(&f.pim, "PROPFIND", &broken, &[("Depth", "1")], ""));
    assert!(
        listing.contains(&format!("{broken}{BROKEN_TASK}.ics")),
        "{listing}"
    );
    let served = text(&ask(
        &f.pim,
        "GET",
        &format!("{broken}{BROKEN_TASK}.ics"),
        &[],
        "",
    ));
    assert!(served.contains("SUMMARY:Renew passport"), "{served}");

    // Every write that would replace the file, or add to a list nobody can name, is refused.
    let rename = "<D:propertyupdate xmlns:D=\"DAV:\"><D:set><D:prop>\
         <D:displayname>Renamed</D:displayname></D:prop></D:set></D:propertyupdate>";
    let answer = ask(&f.pim, "PROPPATCH", &broken, &[], rename);
    assert_eq!(answer.status, Status::MULTI_STATUS, "{}", text(&answer));
    assert!(text(&answer).contains("403 Forbidden"), "{}", text(&answer));
    let mk = "<C:mkcalendar xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:set><D:prop>\
         <D:displayname>Again</D:displayname><C:supported-calendar-component-set><C:comp name=\"VTODO\"/>\
         </C:supported-calendar-component-set></D:prop></D:set></C:mkcalendar>";
    assert_eq!(
        ask(&f.pim, "MKCALENDAR", &broken, &[], mk).status,
        Status::METHOD_NOT_ALLOWED,
        "a list is there"
    );
    let new_todo = vtodo("UID:C0FFEE-REMINDER\r\nSUMMARY:Call the plumber\r\n");
    let answer = ask(
        &f.pim,
        "PUT",
        &format!("{broken}C0FFEE-REMINDER.ics"),
        &[],
        &new_todo,
    );
    assert_eq!(answer.status, Status::FORBIDDEN, "{}", text(&answer));
    let answer = ask(
        &f.pim,
        "DELETE",
        &format!("{broken}{BROKEN_TASK}.ics"),
        &[],
        "",
    );
    assert_eq!(answer.status, Status::FORBIDDEN, "{}", text(&answer));
    assert_eq!(
        f.contacts.get(&task::list_key(BROKEN)).unwrap(),
        damaged_file,
        "the damaged file is byte-identical"
    );
    assert_eq!(
        f.contacts.keys(),
        keys_before,
        "nothing was written anywhere"
    );

    // The good list works as it did.
    let good_href = format!("/calendars/tasks-{LIST}/C0FFEE-REMINDER.ics");
    assert_eq!(
        ask(&f.pim, "PUT", &good_href, &[], &new_todo).status,
        Status::CREATED
    );
    assert_eq!(
        f.contacts.get(&task::list_key(BROKEN)).unwrap(),
        damaged_file,
        "and still the damaged file is as it was"
    );
}

#[path = "changed_test.rs"]
mod changed_test;
