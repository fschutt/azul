//! A contact or an event another device saves while a program's save of it is on its way.

use std::sync::Mutex;

use azul_storage::{ByteRange, ListPage, ListRequest, ObjectInfo, Precondition};

use super::*;
use crate::memory::memory_test::ChangedAfterLook;

#[test]
fn a_contact_another_device_saved_meanwhile_is_not_written_over() {
    let f = fixture();
    let key = format!("contacts/{CARD}.vcf");
    let theirs = CARD_TEXT.replace("END:VCARD", "NOTE:from the phone\r\nEND:VCARD");
    let href = card_href(CARD);
    let etag = ask(&f.pim, "GET", &href, &[], "")
        .header("ETag")
        .unwrap()
        .to_string();
    let (at, text_there) = (key.clone(), theirs.clone());
    let changing = ChangedAfterLook::new(f.contacts.clone(), &key, move |d| {
        d.put(&at, text_there.as_bytes()).unwrap();
    });
    let pim = Pim::new(
        Arc::new(changing),
        f.calendar.clone(),
        Names::in_memory(),
        ADDRESS,
    );
    let mine = CARD_TEXT.replace("END:VCARD", "NOTE:from the desk\r\nEND:VCARD");
    let answer = ask(&pim, "PUT", &href, &[("If-Match", etag.as_str())], &mine);
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(f.contacts.get(&key).unwrap(), theirs.as_bytes());
}

#[test]
fn an_event_another_device_saved_meanwhile_is_not_written_over() {
    let f = fixture();
    let key = event::object_key(EVENT);
    let mut theirs = stored(&f.calendar, EVENT);
    theirs.title = String::from("Standup in room 4");
    let (at_key, json) = (key.clone(), event::to_json(&theirs));
    let changing = ChangedAfterLook::new(f.calendar.clone(), &key, move |d| {
        d.put(&at_key, json.as_bytes()).unwrap();
    });
    let pim = Pim::new(
        f.contacts.clone(),
        Arc::new(changing),
        Names::in_memory(),
        ADDRESS,
    );
    let answer = ask(
        &pim,
        "PUT",
        &format!("/calendars/default/{EVENT}.ics"),
        &[],
        DENTIST,
    );
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(stored(&f.calendar, EVENT).title, "Standup in room 4");
}

/// The event of an occurrence a program moved had no version: when the program sent its series again,
/// what another device had changed in that event since was gone, and the program heard 204.
#[test]
fn a_moved_occurrence_another_device_changed_is_not_written_over() {
    let f = fixture();
    let href = "/calendars/default/yoga.ics";
    assert_eq!(ask(&f.pim, "PUT", href, &[], WEEKLY).status, Status::CREATED);
    let found = |uid: &str| {
        let all = event::load(&*f.calendar).0;
        all.into_iter().find(|e| e.uid == uid).unwrap()
    };
    let friday = || found("yoga@apple#20261008");

    // The program goes on with its own version of it, also after a start of the bridge when it says
    // nothing new.
    let later = WEEKLY.replace("Yoga (Friday)", "Yoga (late Friday)");
    assert_eq!(ask(&f.pim, "PUT", href, &[], &later).status, Status::NO_CONTENT);
    assert_eq!(friday().title, "Yoga (late Friday)");
    let restarted = Pim::new(f.contacts.clone(), f.calendar.clone(), Names::in_memory(), ADDRESS);
    restarted.names.set(Kind::Event, "yoga", &found("yoga@apple").id);
    assert_eq!(ask(&restarted, "PUT", href, &[], &later).status, Status::NO_CONTENT);

    let mut theirs = friday();
    theirs.title = String::from("Yoga with Ana");
    f.calendar.put(&event::object_key(&theirs.id), event::to_json(&theirs).as_bytes()).unwrap();
    let renamed = later.replace("SUMMARY:Yoga\r\n", "SUMMARY:Yoga course\r\n");
    for pim in [&f.pim, &restarted] {
        let answer = ask(pim, "PUT", href, &[], &renamed);
        assert_eq!(answer.status, Status::PRECONDITION_FAILED, "{}", text(&answer));
        assert_eq!(friday().title, "Yoga with Ana");
        assert_eq!(found("yoga@apple").title, "Yoga", "the series is not half saved");
    }

    // The program fetched both again: the series comes without the occurrence.
    let series = renamed.split("BEGIN:VEVENT").take(2).collect::<Vec<_>>().join("BEGIN:VEVENT");
    let answer = ask(&f.pim, "PUT", href, &[], &format!("{series}END:VCALENDAR\r\n"));
    assert_eq!(answer.status, Status::NO_CONTENT, "{}", text(&answer));
    assert_eq!((found("yoga@apple").title.as_str(), friday().title.as_str()), ("Yoga course", "Yoga with Ana"));
}

/// A drive that stops answering at one write, once.
struct FailsOnce {
    inner: Arc<MemoryDrive>,
    /// How many writes go through before that one.
    after: Mutex<Option<usize>>,
}

impl Drive for FailsOnce {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.inner.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.inner.put(key, bytes)
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        let mut after = self.after.lock().unwrap();
        match after.take() {
            Some(0) => return Err(DriveError::Transport(String::from("the drive did not answer"))),
            Some(more) => *after = Some(more - 1),
            None => {}
        }
        self.inner.put_if(key, bytes, condition)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.inner.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.inner.head(key)
    }
}

/// The series was written first, without the day of the occurrence the program had moved, and the drive
/// was gone before the event of that day: the next try heard 412, and the appointment was lost.
#[test]
fn a_series_that_was_cut_half_way_is_whole_after_the_next_try() {
    let href = "/calendars/default/yoga.ics";
    for after in 0..2 {
        let f = fixture();
        let drive = Arc::new(FailsOnce {
            inner: f.calendar.clone(),
            after: Mutex::new(Some(after)),
        });
        let pim = Pim::new(f.contacts.clone(), drive, Names::in_memory(), ADDRESS);
        let new = [("If-None-Match", "*")];
        let cut = ask(&pim, "PUT", href, &new, WEEKLY);
        assert_eq!(cut.status, Status::BAD_GATEWAY, "write {after}: {}", text(&cut));
        // The program looks at the calendar before it tries again.
        let listing = ask(&pim, "PROPFIND", "/calendars/default/", &[("Depth", "1")], "");
        assert_eq!(listing.status, Status::MULTI_STATUS);
        let again = ask(&pim, "PUT", href, &new, WEEKLY);
        assert_eq!(again.status, Status::CREATED, "write {after}: {}", text(&again));
        let mut there: Vec<(String, NaiveDate)> = event::load(&*f.calendar)
            .0
            .into_iter()
            .filter(|e| e.uid.starts_with("yoga@apple"))
            .map(|e| (e.uid, e.date))
            .collect();
        there.sort();
        let whole = [
            (String::from("yoga@apple"), day(2026, 10, 1)),
            (String::from("yoga@apple#20261008"), day(2026, 10, 9)),
        ];
        assert_eq!(there, whole, "write {after}: each once");
    }
}

/// Without a connection the files are listed and cannot be read: the names programs had given their
/// calendars and events were forgotten for good, and were not found any more once it was back.
#[test]
fn a_drive_that_does_not_answer_costs_no_name_a_program_gave() {
    let f = fixture();
    let drive = Unreadable::over(&f.calendar);
    let pim = Pim::new(
        f.contacts.clone(),
        drive.clone(),
        Names::in_memory(),
        ADDRESS,
    );
    pim.names.set(Kind::Calendar, "MY-WORK", WORK);
    pim.names.set(Kind::Event, "REVIEW-UPPER", WORK_EVENT);
    *drive.keys.lock().unwrap() = f.calendar.keys();
    let offline = ask(&pim, "PROPFIND", "/calendars/", &[("Depth", "1")], "");
    assert_eq!(offline.status, Status::MULTI_STATUS);
    drive.keys.lock().unwrap().clear();
    let back = ask(&pim, "GET", "/calendars/MY-WORK/REVIEW-UPPER.ics", &[], "");
    assert_eq!(back.status, Status::OK, "{}", text(&back));
}

/// A fixture with one to-do in one list, and that to-do.
fn with_a_to_do() -> (Fixture, Task) {
    let f = fixture();
    let list = TaskList::new(LIST.to_string(), String::from("Home"), 1);
    f.contacts
        .put(&list.key(), task::list_to_json(&list).as_bytes())
        .unwrap();
    let made = day(2026, 10, 1).and_time(at(8, 0));
    let rent = Task::new(
        TASK.to_string(),
        LIST.to_string(),
        String::from("Pay rent"),
        made,
    );
    f.contacts
        .put(&rent.key(), task::task_to_json(&rent).as_bytes())
        .unwrap();
    (f, rent)
}

/// A program's delete, and its save of a to-do, of a file that another device saved a moment ago.
#[test]
fn what_another_device_saved_meanwhile_is_neither_deleted_nor_written_over() {
    let (f, rent) = with_a_to_do();
    let to_do = format!("/calendars/tasks-{LIST}/{TASK}.ics");
    let save = vtodo(&format!("UID:{TASK}\r\nSUMMARY:Pay the rent\r\n"));
    let mut theirs = rent.clone();
    theirs.title = String::from("Pay rent by Friday");
    let theirs = task::task_to_json(&theirs);
    let originals = [
        (rent.key(), task::task_to_json(&rent)),
        (format!("contacts/{CARD}.vcf"), CARD_TEXT.to_string()),
        (
            event::object_key(EVENT),
            event::to_json(&stored(&f.calendar, EVENT)),
        ),
    ];
    let card = CARD_TEXT.replace("END:VCARD", "NOTE:from the phone\r\nEND:VCARD");
    let mut event = stored(&f.calendar, EVENT);
    event.title = String::from("Standup in room 4");
    let event = event::to_json(&event);
    let cases = [
        (
            "PUT",
            to_do.clone(),
            save.as_str(),
            rent.key(),
            theirs.clone(),
            true,
        ),
        ("DELETE", to_do, "", rent.key(), theirs, true),
        (
            "DELETE",
            card_href(CARD),
            "",
            format!("contacts/{CARD}.vcf"),
            card,
            true,
        ),
        (
            "DELETE",
            format!("/calendars/default/{EVENT}.ics"),
            "",
            event::object_key(EVENT),
            event,
            false,
        ),
    ];
    for (method, href, body, key, saved, in_contacts) in cases {
        let inner = if in_contacts {
            &f.contacts
        } else {
            &f.calendar
        };
        let before = originals.iter().find(|(name, _)| *name == key);
        inner.put(&key, before.unwrap().1.as_bytes()).unwrap();
        let (at_key, bytes) = (key.clone(), saved.clone());
        let changing = Arc::new(ChangedAfterLook::new(inner.clone(), &key, move |d| {
            d.put(&at_key, bytes.as_bytes()).unwrap();
        }));
        let (contacts, calendar): (Arc<dyn Drive>, Arc<dyn Drive>) = if in_contacts {
            (changing, f.calendar.clone())
        } else {
            (f.contacts.clone(), changing)
        };
        let pim = Pim::new(contacts, calendar, Names::in_memory(), ADDRESS);
        let answer = ask(&pim, method, &href, &[], body);
        assert_eq!(
            answer.status,
            Status::PRECONDITION_FAILED,
            "{method} {href}: {}",
            text(&answer)
        );
        assert_eq!(
            inner.get(&key).unwrap(),
            saved.as_bytes(),
            "{method} {href}"
        );
    }
}

#[test]
fn a_drive_that_does_not_answer_costs_no_name_of_a_to_do() {
    let (f, _) = with_a_to_do();
    let drive = Unreadable::over(&f.contacts);
    let pim = Pim::new(
        drive.clone(),
        f.calendar.clone(),
        Names::in_memory(),
        ADDRESS,
    );
    pim.names.set(Kind::Todo, "RENT-UPPER", TASK);
    drive
        .keys
        .lock()
        .unwrap()
        .extend(f.contacts.keys().into_iter().filter(|k| k.contains(TASK)));
    let listing = ask(
        &pim,
        "PROPFIND",
        &format!("/calendars/tasks-{LIST}/"),
        &[("Depth", "1")],
        "",
    );
    assert_eq!(listing.status, Status::MULTI_STATUS);
    drive.keys.lock().unwrap().clear();
    let back = ask(
        &pim,
        "GET",
        &format!("/calendars/tasks-{LIST}/RENT-UPPER.ics"),
        &[],
        "",
    );
    assert_eq!(back.status, Status::OK, "{}", text(&back));
}
