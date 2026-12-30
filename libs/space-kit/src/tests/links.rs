use zeroize::Zeroizing;

use super::*;

struct Lab {
    dir: TempDir,
    owner: Service,
    space: Space,
}

impl Lab {
    fn new() -> Lab {
        let dir = folder();
        let owner = Computer::new(dir.path(), "owner").connect().unwrap();
        let space = owner.space("books", true).unwrap();
        let drive = space.drive().unwrap();
        drive.put("out/report.pdf", b"the report").unwrap();
        drive.put("out/data/table.csv", b"1,2,3").unwrap();
        drive.put("private.txt", b"private").unwrap();
        Lab { dir, owner, space }
    }

    fn member(&self, name: &'static str) -> Service {
        Computer::new(self.dir.path(), name).join(&self.owner.invite_member(name).unwrap()).unwrap()
    }

    fn open(&self, link: &LinkInfo, visitor: &Visitor<'_>) -> Result<SharedLink> {
        SharedLink::open(Computer::new(self.dir.path(), "visitor").desk(), &link.url, visitor)
    }

    fn link(&self, path: &str, settings: LinkSettings) -> LinkInfo {
        self.space.create_link(path, &settings).unwrap()
    }
}

fn anyone() -> Visitor<'static> {
    Visitor { device: [1; 16], ..Visitor::default() }
}

fn as_member(service: &Service) -> Visitor<'_> {
    Visitor { service: Some(service), device: [2; 16], log_ok: true, ..Visitor::default() }
}

fn refused<T>(result: Result<T>) -> String {
    denied(result.map(|_| ()))
}

#[test]
fn a_link_to_a_file_opens_that_file_and_nothing_else() {
    let lab = Lab::new();
    let link = lab.link("out/report.pdf", LinkSettings::default());
    let open = lab.open(&link, &anyone()).unwrap();
    assert_eq!(open.files(), [SharedFile { name: "report.pdf".into(), size: 10 }]);
    assert_eq!(open.download("report.pdf").unwrap(), b"the report");
    assert!(matches!(open.read("private.txt"), Err(DriveError::NotFound { .. })));
    denied(open.upload("x", b"x"));
    let listed = lab.space.links().unwrap();
    assert_eq!((listed.len(), listed[0].downloads, &listed[0].url), (1, 1, &link.url));

    // The id without the key, and with another key.
    let without = link.url.split('#').next().unwrap().to_string();
    let desk = || Computer::new(lab.dir.path(), "x").desk();
    assert!(matches!(SharedLink::open(desk(), &without, &anyone()), Err(DriveError::InvalidConfig(_))));
    let other = lab.link("private.txt", LinkSettings::default());
    let mixed = format!("{without}#{}", other.url.split('#').nth(1).unwrap());
    refused(SharedLink::open(desk(), &mixed, &anyone()));
}

#[test]
fn a_link_to_a_folder_is_the_folder_as_it_was() {
    let lab = Lab::new();
    let settings = LinkSettings {
        title: Some("Numbers".into()),
        message: Some("See the table.".into()),
        watermark: true,
        ..LinkSettings::default()
    };
    let link = lab.link("out/", settings);
    lab.space.drive().unwrap().put("out/later.txt", b"later").unwrap();
    let open = lab.open(&link, &anyone()).unwrap();
    let names: Vec<_> = open.files().into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["out/data/table.csv", "out/report.pdf"]);
    assert_eq!((open.title(), open.message()), (Some("Numbers"), Some("See the table.")));
    assert!(open.watermark().unwrap().starts_with(&format!("link {} · 20", link.id)));
    assert!(matches!(lab.space.create_link("none.txt", &LinkSettings::default()), Err(DriveError::NotFound { .. })));
    assert!(lab.space.create_link("/", &LinkSettings::default()).is_err());
}

#[test]
fn a_revoked_link_is_over_at_once_and_a_key_change_leaves_the_others() {
    let lab = Lab::new();
    let (gone, stays) = (lab.link("out/", LinkSettings::default()), lab.link("private.txt", LinkSettings::default()));
    let open = lab.open(&gone, &anyone()).unwrap();
    open.read("out/report.pdf").unwrap();
    lab.space.revoke_link(&gone.id).unwrap();
    denied(open.read("out/data/table.csv"));
    refused(lab.open(&gone, &anyone()));
    assert!(matches!(lab.space.revoke_link(&gone.id), Err(DriveError::NotFound { .. })));
    assert!(matches!(lab.space.revoke_link("abcdefghijkl"), Err(DriveError::NotFound { .. })));

    let anna = lab.member("anna");
    lab.space.grant("anna", Role::Editor).unwrap();
    // A record that somebody damaged keeps nobody from being removed.
    std::fs::write(lab.dir.path().join("links/abcdefghijkl.json"), b"{ rubbish").unwrap();
    let hers = anna.space("books", false).unwrap().create_link("private.txt", &LinkSettings::default()).unwrap();
    lab.space.revoke("anna").unwrap();
    refused(lab.open(&hers, &anyone()));
    assert_eq!(lab.open(&stays, &anyone()).unwrap().read("private.txt").unwrap(), b"private");
    let ids: Vec<_> = lab.space.links().unwrap().into_iter().map(|l| l.id).collect();
    assert_eq!(ids, [stays.id]);
}

#[test]
fn a_password_is_needed_and_guesses_are_counted() {
    let lab = Lab::new();
    let settings = LinkSettings { password: Some(Zeroizing::new("apfel baum".into())), ..LinkSettings::default() };
    let link = lab.link("private.txt", settings);
    assert!(refused(lab.open(&link, &anyone())).contains("password"));
    let with = |password| Visitor { password: Some(password), ..anyone() };
    assert_eq!(lab.open(&link, &with("apfel baum")).unwrap().read("private.txt").unwrap(), b"private");
    for _ in 0..5 {
        assert!(refused(lab.open(&link, &with("birne"))).contains("wrong"));
    }
    assert!(refused(lab.open(&link, &with("apfel baum"))).contains("too many"));
    // Somebody else with the right password still gets in.
    let another = |device: u8, password| Visitor { device: [device; 16], ..with(password) };
    assert_eq!(lab.open(&link, &another(9, "apfel baum")).unwrap().read("private.txt").unwrap(), b"private");
    assert!(!anywhere(lab.dir.path(), b"apfel baum"));
}

#[test]
fn dates_and_counts_end_a_link() {
    let lab = Lab::new();
    let now = crate::util::now();
    let day = 86_400;
    let ended = LinkSettings { expires_at: Some(now - 1), ..LinkSettings::default() };
    assert!(matches!(lab.space.create_link("private.txt", &ended), Err(DriveError::InvalidConfig(_))));
    let later = lab.link("private.txt", LinkSettings { not_before: Some(now + day), ..LinkSettings::default() });
    assert!(refused(lab.open(&later, &anyone())).contains("opens later"));

    // Each is opened as soon as it is made: its time runs, and a busy computer is slow.
    let soon = || LinkSettings { expires_at: Some(crate::util::now() + 2), ..LinkSettings::default() };
    let after_open = || LinkSettings { expires_after_open: Some(1), ..LinkSettings::default() };
    let idle = || LinkSettings { idle_expiry: Some(2), ..LinkSettings::default() };
    let [short, after_open, idle] = [&soon as &dyn Fn() -> LinkSettings, &after_open, &idle].map(|settings| {
        let link = lab.link("private.txt", settings());
        lab.open(&link, &anyone()).unwrap();
        link
    });
    std::thread::sleep(Duration::from_millis(3100));
    for link in [&short, &after_open, &idle] {
        assert!(refused(lab.open(link, &anyone())).contains("expired"));
    }

    let once = lab.link("out/", LinkSettings { one_time: true, ..LinkSettings::default() });
    lab.open(&once, &anyone()).unwrap();
    let open = lab.open(&once, &anyone()).unwrap();
    open.download("out/report.pdf").unwrap();
    open.download("out/data/table.csv").unwrap();
    refused(lab.open(&once, &anyone()));

    let twice = lab.link("private.txt", LinkSettings { max_downloads: Some(2), ..LinkSettings::default() });
    for _ in 0..2 {
        lab.open(&twice, &anyone()).unwrap().download("private.txt").unwrap();
    }
    refused(lab.open(&twice, &anyone()));

    let devices = lab.link("private.txt", LinkSettings { max_devices: Some(1), ..LinkSettings::default() });
    lab.open(&devices, &anyone()).unwrap();
    lab.open(&devices, &anyone()).unwrap();
    refused(lab.open(&devices, &Visitor { device: [9; 16], ..Visitor::default() }));

    let bytes = lab.link("private.txt", LinkSettings { max_bytes: Some(10), ..LinkSettings::default() });
    denied(lab.open(&bytes, &anyone()).unwrap().read("private.txt"));
}

#[test]
fn a_link_for_some_people_opens_for_them_only() {
    let lab = Lab::new();
    let (anna, ben) = (lab.member("anna"), lab.member("ben"));
    lab.space.grant("ben", Role::Viewer).unwrap();
    let to = |audience| LinkSettings { audience, ..LinkSettings::default() };

    let people = lab.link("private.txt", to(Audience::People(vec!["anna".into()])));
    assert!(refused(lab.open(&people, &anyone())).contains("sign in"));
    refused(lab.open(&people, &as_member(&ben)));
    assert_eq!(lab.open(&people, &as_member(&anna)).unwrap().read("private.txt").unwrap(), b"private");

    let signed_in = lab.link("private.txt", to(Audience::SignedIn));
    refused(lab.open(&signed_in, &anyone()));
    lab.open(&signed_in, &as_member(&anna)).unwrap();

    let members = lab.link("private.txt", to(Audience::SpaceMembers));
    refused(lab.open(&members, &as_member(&anna)));
    lab.open(&members, &as_member(&ben)).unwrap();

    let ask = lab.link("private.txt", to(Audience::Approval));
    refused(lab.open(&ask, &as_member(&anna)));
    let desk = Computer::new(lab.dir.path(), "x").desk();
    SharedLink::ask(&desk, &ask.url, &anna).unwrap();
    assert!(matches!(SharedLink::ask(&desk, &people.url, &anna), Err(DriveError::Conflict { .. })));
    let waiting = lab.space.links().unwrap().into_iter().find(|l| l.id == ask.id).unwrap().waiting;
    assert_eq!(waiting, ["anna"]);
    assert!(matches!(lab.space.approve(&ask.id, "ben"), Err(DriveError::NotFound { .. })));
    lab.space.approve(&ask.id, "anna").unwrap();
    assert_eq!(lab.open(&ask, &as_member(&anna)).unwrap().read("private.txt").unwrap(), b"private");
    refused(lab.open(&ask, &as_member(&ben)));

    // A device that is out of the account is nobody.
    lab.owner.remove_member("anna", false).unwrap();
    refused(lab.open(&people, &as_member(&anna)));
}

#[test]
fn the_sharer_hears_of_opens_and_visitors_know_it() {
    let lab = Lab::new();
    let anna = lab.member("anna");
    let logged = LinkSettings { audience: Audience::SignedIn, open_log: true, ..LinkSettings::default() };
    let link = lab.link("private.txt", logged);
    let unaware = Visitor { log_ok: false, ..as_member(&anna) };
    assert!(refused(lab.open(&link, &unaware)).contains("sees who"));
    lab.open(&link, &as_member(&anna)).unwrap();
    let first = lab.link("private.txt", LinkSettings { notify: Notify::FirstOpen, ..LinkSettings::default() });
    lab.open(&first, &anyone()).unwrap();
    lab.open(&first, &anyone()).unwrap();
    let links = lab.space.links().unwrap();
    let opens = |id: &str| links.iter().find(|l| l.id == id).unwrap().opens.clone();
    assert_eq!(opens(&link.id)[0].who.as_deref(), Some("anna"));
    assert_eq!(opens(&first.id).len(), 1);
    assert_eq!(opens(&first.id)[0].who, None);
    let anonymous = LinkSettings { open_log: true, ..LinkSettings::default() };
    assert!(matches!(lab.space.create_link("private.txt", &anonymous), Err(DriveError::InvalidConfig(_))));
    let audit: Vec<_> = lab.space.audit().unwrap().into_iter().map(|l| (l.by, l.text)).collect();
    assert!(audit.contains(&("anna".into(), format!("opened the link {}", link.id))));
}

#[test]
fn a_preview_is_shown_and_not_saved() {
    let lab = Lab::new();
    let link = lab.link("private.txt", LinkSettings { preview_only: true, ..LinkSettings::default() });
    let open = lab.open(&link, &anyone()).unwrap();
    assert!(open.preview_only() && !open.allow_reshare());
    assert_eq!(open.read("private.txt").unwrap(), b"private");
    denied(open.download("private.txt"));
}

#[test]
fn a_link_that_takes_files_adds_to_its_folder_only() {
    let lab = Lab::new();
    let write = || LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.link("out/", write());
    let open = lab.open(&link, &anyone()).unwrap();
    open.upload("from outside.txt", b"hello").unwrap();
    open.upload("report.pdf", b"a new report").unwrap();
    for bad in ["../private.txt", "", "a//b", "/x"] {
        assert!(open.upload(bad, b"x").is_err(), "{bad}");
    }
    let drive = lab.space.drive().unwrap();
    assert_eq!(drive.get("out/from outside.txt").unwrap(), b"hello");
    assert_eq!(drive.get("out/report.pdf").unwrap(), b"a new report");
    assert_eq!(drive.get("private.txt").unwrap(), b"private");
    assert_eq!(lab.space.versions("out/report.pdf").unwrap().len(), 2, "what was there stays a version");

    let file = lab.link("private.txt", write());
    lab.open(&file, &anyone()).unwrap().upload("any name", b"changed").unwrap();
    assert_eq!(lab.space.drive().unwrap().get("private.txt").unwrap(), b"changed");

    // What was sent before the link ended is in the space, and nothing comes after.
    open.upload("last.txt", b"last").unwrap();
    lab.space.revoke_link(&link.id).unwrap();
    denied(open.upload("late.txt", b"late"));
    let there = names(lab.space.drive().unwrap().as_ref());
    assert!(there.contains(&"out/last.txt".to_string()) && !there.iter().any(|n| n.contains("late")), "{there:?}");
}

/// A folder that somebody syncs has the record of the sync inside. Nobody who has a link is given it or writes it.
#[test]
fn the_record_of_a_synced_folder_is_in_no_link_and_nobody_sends_one() {
    let lab = Lab::new();
    let record = "out/.azlin/sync/record.json";
    lab.space.drive().unwrap().put(record, b"what was deleted here").unwrap();
    let link = lab.link("out/", LinkSettings { write: true, ..LinkSettings::default() });
    let open = lab.open(&link, &anyone()).unwrap();
    assert_eq!(open.files().len(), 2, "{:?}", open.files());
    for name in [".azlin/sync/record.json", "data/.azlin/sync/record.json", ".AZLIN/sync/record.json"] {
        denied(open.upload(name, b"rubbish"));
    }
    // Past the program of a visitor, and of a member that only sends files.
    let ulla = lab.member("ulla");
    lab.space.grant("ulla", Role::Uploader).unwrap();
    denied(ulla.space("books", false).unwrap().drive().unwrap().put("new/.azlin/sync/record.json", b"rubbish"));
    crate::uploads::uploads_test::leave_unchecked(&lab.space, &ulla, "new/.azlin/sync/record.json");
    let drive = lab.space.drive().unwrap();
    assert_eq!(drive.get(record).unwrap(), b"what was deleted here");
    assert!(!names(drive.as_ref()).iter().any(|name| name.starts_with("new/")));
}

#[test]
fn a_download_that_uses_a_link_up_loses_no_file_that_was_sent_before() {
    let lab = Lab::new();
    let link = lab.link("out/", LinkSettings { one_time: true, write: true, ..LinkSettings::default() });
    let (first, second) = (lab.open(&link, &anyone()).unwrap(), lab.open(&link, &anyone()).unwrap());
    first.upload("cv.txt", b"cv").unwrap();
    second.upload("letter.txt", b"letter").unwrap();
    first.download("out/report.pdf").unwrap();
    denied(second.upload("late.txt", b"late"));
    crate::links::links_test::leave_past_the_desk(&second, b"late");
    let there = names(lab.space.drive().unwrap().as_ref());
    assert!(there.contains(&"out/cv.txt".into()) && there.contains(&"out/letter.txt".into()), "{there:?}");
    assert!(!there.contains(&"out/file".into()), "what is sent past the end is not taken: {there:?}");
}

#[test]
fn the_audit_keeps_the_links_that_ended_and_those_of_somebody_who_is_gone() {
    let lab = Lab::new();
    let anna = lab.member("anna");
    lab.space.grant("anna", Role::Editor).unwrap();
    let logged = LinkSettings { audience: Audience::SignedIn, open_log: true, ..LinkSettings::default() };
    let hers = anna.space("books", false).unwrap();
    let ended = hers.create_link("private.txt", &logged).unwrap();
    lab.open(&ended, &as_member(&lab.owner)).unwrap();
    hers.revoke_link(&ended.id).unwrap();
    let left = hers.create_link("private.txt", &LinkSettings::default()).unwrap();
    lab.owner.remove_member("anna", false).unwrap();
    assert!(lab.space.links().unwrap().is_empty());
    let audit: Vec<_> = lab.space.audit().unwrap().into_iter().map(|l| (l.by, l.text)).collect();
    for (by, text) in [
        ("anna", format!("made the link {}", ended.id)),
        ("owner", format!("opened the link {}", ended.id)),
        ("", format!("the link {} ended", ended.id)),
        ("anna", format!("made the link {}", left.id)),
        ("", format!("the link {} ended", left.id)),
    ] {
        assert!(audit.contains(&(by.to_string(), text.clone())), "{text}: {audit:?}");
    }
}

/// The change of the record of a link.
fn of_a_link(key: &str, condition: &Precondition) -> bool {
    key.starts_with("links/") && matches!(condition, Precondition::Matches(_))
}

/// A file that is sent at the very moment a link ends is in the space, or its sender hears that it is not.
#[test]
fn a_file_that_lands_while_a_link_is_revoked_is_in_the_space() {
    for asked_before in [false, true] {
        let dir = folder();
        let pc = Computer::new(dir.path(), "owner");
        let space = pc.connect().unwrap().space("books", true).unwrap();
        space.drive().unwrap().put("in/form.txt", b"form").unwrap();
        let link = space.create_link("in/", &LinkSettings { write: true, ..LinkSettings::default() }).unwrap();
        let visit = || SharedLink::open(Computer::new(dir.path(), "x").desk(), &link.url, &anyone()).unwrap();
        let (open, after) = (visit(), visit());

        let (drive, then) = meanwhile(dir.path(), |key, _| key.contains("/c/"));
        let revoking = Service::connect(Host { drive, ..pc.host() }, "owner").unwrap().space("books", false).unwrap();
        let answer = Arc::new(Mutex::new(None));
        let said = Arc::clone(&answer);
        *then.lock().unwrap() = Some(Box::new(move || {
            *said.lock().unwrap() = Some(if asked_before {
                // The visitor asked whether the link takes files a moment ago. Now the file is there.
                crate::links::links_test::leave_past_the_desk(&open, b"last");
                Ok(())
            } else {
                open.upload("file", b"last")
            });
        }));
        revoking.revoke_link(&link.id).unwrap();
        answer.lock().unwrap().take().expect("nothing was sent meanwhile").unwrap();
        denied(after.upload("late.txt", b"late"));
        // Another start of the program finds it, too: nothing of this is in the memory of the one that revoked.
        let drive = pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
        assert_eq!(names(drive.as_ref()), ["in/file", "in/form.txt"], "asked before: {asked_before}");
        assert_eq!(drive.get("in/file").unwrap(), b"last");
    }
}

/// Whoever writes the folder takes the end of a link out of its record. The end is signed, so nothing comes in, also
/// not from an owner who was put out of the space and knows the key of the link.
#[test]
fn nobody_takes_back_the_end_of_a_link_that_takes_files() {
    let lab = Lab::new();
    let anna = lab.member("anna");
    lab.space.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = hers.create_link("out/", &write).unwrap();
    let open = lab.open(&link, &anyone()).unwrap();
    let before = names(hers.drive().unwrap().as_ref());
    hers.revoke("owner").unwrap();
    hers.revoke_link(&link.id).unwrap();

    crate::links::links_test::leave_past_the_desk(&open, b"his");
    let boxes: Vec<String> = azul_storage::ops::list_all(hers.bucket.as_ref(), "d/").unwrap().into_iter().map(|o| o.key).collect();
    assert_eq!(boxes.len(), 1);
    let at = lab.dir.path().join(format!("links/{}.json", link.id));
    let record = std::fs::read(&at).unwrap();
    std::fs::write(&at, crate::links::links_test::bring_back(&record, &link.id, &boxes)).unwrap();
    assert_eq!(names(hers.drive().unwrap().as_ref()), before);
    assert!(refused(lab.open(&link, &anyone())).contains("revoked"));
    denied(open.upload("more.txt", b"more"));
    assert!(hers.links().unwrap().is_empty());
    // Its record says that nobody finished the end: then a manager decides, and sees that it came through the link.
    let held = hers.held_files().unwrap();
    assert_eq!(held.iter().map(|file| file.link.as_deref()).collect::<Vec<_>>(), [Some(&link.id[..])]);
    // Another start of the program knows nothing but what lies there.
    assert_eq!(names(anna.space("books", false).unwrap().drive().unwrap().as_ref()), before);
}

#[test]
fn a_file_that_lands_while_a_download_uses_the_link_up_is_in_the_space() {
    let lab = Lab::new();
    let link = lab.link("out/", LinkSettings { one_time: true, write: true, ..LinkSettings::default() });
    let (drive, then) = meanwhile(lab.dir.path(), of_a_link);
    let first = SharedLink::open(LinkDesk::new(drive), &link.url, &anyone()).unwrap();
    let second = lab.open(&link, &anyone()).unwrap();
    *then.lock().unwrap() = Some(Box::new(move || crate::links::links_test::leave_past_the_desk(&second, b"letter")));
    assert_eq!(first.download("out/report.pdf").unwrap(), b"the report");
    assert!(then.lock().unwrap().is_none(), "nothing was sent meanwhile");
    assert_eq!(lab.space.drive().unwrap().get("out/file").unwrap(), b"letter");
}

/// A program that takes a new number for its device before each try guesses for an hour, and then the link takes no password from anybody until the hour is
/// over.
#[test]
fn all_visitors_together_have_so_many_wrong_passwords() {
    let lab = Lab::new();
    let settings = LinkSettings { password: Some(Zeroizing::new("apfel baum".into())), ..LinkSettings::default() };
    let link = lab.link("private.txt", settings);
    let with = |device: u32, password| {
        let mut token = [0; 16];
        token[..4].copy_from_slice(&device.to_be_bytes());
        Visitor { device: token, password: Some(password), ..anyone() }
    };
    // Most of the hour is written into the link: each try costs a second.
    assert!(refused(lab.open(&link, &with(1, "birne"))).contains("wrong"));
    let desk = Computer::new(lab.dir.path(), "visitor").desk();
    crate::links::links_test::set_wrong_passwords(&desk, &link.id, azlin_linkpass::guesses::GUESSES_OF_ALL - 1);
    lab.open(&link, &with(2, "apfel baum")).unwrap();
    assert!(refused(lab.open(&link, &with(3, "birne"))).contains("wrong"));
    assert!(refused(lab.open(&link, &with(4, "apfel baum"))).contains("too many"));
}

/// Visitors fill a link up to the bytes that its maker says, and not further. A file that is too large uses up nothing.
#[test]
fn a_link_takes_so_many_bytes_and_no_more() {
    let lab = Lab::new();
    let settings = LinkSettings { write: true, max_upload_bytes: Some(10), ..LinkSettings::default() };
    let open = lab.open(&lab.link("out/", settings), &anyone()).unwrap();
    open.upload("six.txt", b"123456").unwrap();
    assert!(refused(open.upload("five.txt", b"12345")).contains("no more files"));
    open.upload("four.txt", b"1234").unwrap();
    assert!(refused(open.upload("one.txt", b"1")).contains("no more files"));
    let drive = lab.space.drive().unwrap();
    assert_eq!((drive.get("out/six.txt").unwrap(), drive.get("out/four.txt").unwrap()), (b"123456".to_vec(), b"1234".to_vec()));
    assert!(drive.get("out/five.txt").is_err() && drive.get("out/one.txt").is_err());
}
