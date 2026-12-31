//! The window for a link that somebody has sent: nobody is asked before the person presses Open, and only what the link gives is saved.

use azul_storage::testing::TempDir;

use super::*;

const LINK: &str = "azlin://drive/l/mnopqrstuvwx#AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn storage() -> StorageAddress {
    azlin_linkkit::testing::elsewhere()
}

/// A whole link, as the page of links and AzDrive write it.
fn whole_link() -> LinkUrl {
    azlin_linkkit::testing::Storage::link("azlin://drive").at_storage(storage())
}

fn window() -> Dialog {
    Dialog::new(1, Ok(whole_link()), |_| None)
}

fn row(name: &str, size: u64) -> Row {
    Row { name: name.to_string(), size }
}

/// A window that shows these files.
fn with_files(rights: Rights, rows: Vec<Row>) -> Dialog {
    with(rights, Sends::No, rows)
}

fn with(rights: Rights, sends: Sends, rows: Vec<Row>) -> Dialog {
    let mut d = window();
    d.done(LinkDone::Shows(Shows::Files(Box::new(Opened {
        front: Front::default(),
        link: String::from("7QJ2"),
        rights,
        watermark: Switch::Off,
        sends,
        rows,
        drive: Arc::new(azul_storage::LocalDrive::without_manifest("unused")),
        seen: None,
    }))));
    d
}

fn work(starts: Option<Starts>) -> Option<LinkWork> {
    match starts {
        Some(Starts::Work(work)) => Some(work),
        Some(Starts::Save(..) | Starts::Pick | Starts::Browser(_)) | None => None,
    }
}

#[test]
fn a_link_is_told_from_the_other_texts_that_the_system_opens() {
    let text = whole_link().to_text();
    let read = link_in(&format!("  {}\n", text.as_str())).expect("a link").expect("a whole one");
    assert!(read == whole_link());
    assert_eq!(read.storage(), Some(&storage()));

    // Cut off in the mail: it is a link, and the window says that a part is missing.
    assert!(link_in("azlin://drive/l/mnopqrstuvwx").is_some_and(|link| link.is_err()));
    for other in [storage().to_string(), "azlin://meet/l/a#b".into(), "https://example.org/".into(), "azlin://drive/x".into(), String::new()] {
        assert!(link_in(&other).is_none(), "{other}");
    }
}

#[test]
fn a_click_on_a_link_asks_nobody_until_open_is_pressed() {
    let mut d = Dialog::new(1, Ok(whole_link()), |storage| (*storage == self::storage()).then(|| String::from("Example Ltd")));
    assert!(matches!(d.shows, Shows::Begin(at) if at == storage()));
    assert_eq!(who(&d, &storage()), "Example Ltd");
    assert!(matches!(work(d.on(LinkEvent::Open)), Some(LinkWork::Begin)));
    assert!(d.on(LinkEvent::Open).is_none(), "the second press of a double click");

    // The answer did not come. She can press again.
    d.done(LinkDone::Failed(Text::key("azdrive-storage-silent")));
    assert!(matches!(work(d.on(LinkEvent::Open)), Some(LinkWork::Begin)));
}

#[test]
fn a_link_without_its_storage_is_opened_by_its_page() {
    let without = LinkUrl::parse(LINK).expect("a link");
    let mut d = Dialog::new(1, Ok(without), |_| None);
    assert!(matches!(d.shows, Shows::NoWay(NoWay::NoStorage)));
    assert!(d.on(LinkEvent::Browser).is_none(), "azlin:// has no page");

    let page = LINK.replace("azlin://drive", "https://files.example.org");
    let mut d = Dialog::new(1, LinkUrl::parse(&page), |_| None);
    assert!(matches!(d.on(LinkEvent::Browser), Some(Starts::Browser(url)) if url == page));

    let cut = Dialog::new(1, LinkUrl::parse("azlin://drive/l/AAAA"), |_| None);
    assert!(matches!(cut.shows, Shows::NoWay(NoWay::NotWhole)));
}

#[test]
fn a_password_is_sent_once_and_the_field_is_empty_after_it() {
    let mut d = window();
    d.done(LinkDone::Shows(Shows::Password { typed: Zeroizing::default(), left: None }));
    assert!(d.on(LinkEvent::Open).is_none(), "no password was typed");
    assert!(d.on(LinkEvent::Typed(String::from("apple tree"))).is_none());
    let Some(LinkWork::Does(Does::Password(sent))) = work(d.on(LinkEvent::Open)) else {
        panic!("the password goes to the storage");
    };
    assert_eq!(sent.as_str(), "apple tree");
    assert!(matches!(&d.shows, Shows::Password { typed, .. } if typed.is_empty()));
}

#[test]
fn everything_is_saved_with_its_folders_and_one_file_alone() {
    let rows = vec![row("a.txt", 1), row("photos/1.jpg", 2), row("photos/2026/2.jpg", 3), row("b.txt", 4)];
    let mut d = with_files(Rights::Download, rows);
    let saved = |starts: Option<Starts>| match starts {
        Some(Starts::Save(_, source, items)) => {
            assert_eq!(source, "link:7QJ2");
            items.into_iter().map(|item| (item.key, item.is_folder)).collect::<Vec<_>>()
        }
        Some(Starts::Work(_) | Starts::Pick | Starts::Browser(_)) | None => Vec::new(),
    };
    let all = saved(d.on(LinkEvent::SaveAll));
    assert_eq!(all, [("a.txt".to_string(), false), ("photos/".to_string(), true), ("b.txt".to_string(), false)]);
    assert_eq!(saved(d.on(LinkEvent::Save(2))), [("photos/2026/2.jpg".to_string(), false)]);
    assert!(d.on(LinkEvent::Save(4)).is_none(), "there is no such row");

    // The copy goes on when the window is closed.
    let stop = Arc::clone(&d.stop);
    drop(d);
    assert!(!stop.load(Ordering::SeqCst));
}

#[test]
fn a_link_that_only_shows_its_files_saves_none() {
    let mut d = with_files(Rights::PreviewOnly, vec![row("plan.txt", 1), row("film.mp4", 2)]);
    assert!(d.on(LinkEvent::SaveAll).is_none());
    assert!(d.on(LinkEvent::Save(0)).is_none());
    assert!(d.on(LinkEvent::Pick).is_none(), "it takes no files");
    assert!(d.on(LinkEvent::Show(1)).is_none(), "a film is not shown here");
    assert!(matches!(work(d.on(LinkEvent::Show(0))), Some(LinkWork::Show(_, file, PreviewKind::Text)) if file.name == "plan.txt"));

    let stop = Arc::clone(&d.stop);
    drop(d);
    assert!(stop.load(Ordering::SeqCst), "nobody waits for the answer any more");
}

/// Somebody asks for files, so there is none to save. RED when the window offers to save something, or shows an empty list without a word.
#[test]
fn a_link_without_files_says_so_and_takes_files() {
    let mut d = with(Rights::Download, Sends::Files, Vec::new());
    assert_eq!(d.files().and_then(Opened::has_none), Some("azdrive-openlink-wants-files"));
    assert!(d.on(LinkEvent::SaveAll).is_none());
    assert!(matches!(d.on(LinkEvent::Pick), Some(Starts::Pick)));

    let empty = with(Rights::Download, Sends::No, Vec::new());
    assert_eq!(empty.files().and_then(Opened::has_none), Some("azdrive-openlink-empty"));
    let full = with(Rights::Download, Sends::Files, vec![row("plan.txt", 1)]);
    assert_eq!(full.files().and_then(Opened::has_none), None);
}

/// The storage counts the devices that have opened a link. The second visit of this computer is the same device.
#[test]
fn this_computer_keeps_its_number_for_a_link() {
    let dir = TempDir::new("link-number");
    let accounts = Accounts::beside(Some(&dir.path().join("drives.json")));
    let file = |link: &LinkUrl| number_file(&accounts, &storage(), link).expect("a folder");
    let first = file(&whole_link());
    let second = file(&LinkUrl::parse(LINK).expect("a link"));
    assert_ne!(first, second, "two links could tell that one computer has opened both");

    assert_eq!(number_in(&first), None);
    durable::replace(&first, &[7; 16], Mode::Private).unwrap();
    assert_eq!(number_in(&first), Some(DeviceToken::from_bytes([7; 16])));
    durable::replace(&first, &[7; 17], Mode::Private).unwrap();
    assert_eq!(number_in(&first), None, "this is no number");
}

#[test]
fn whoever_has_to_be_let_in_sends_a_message_once() {
    let mut d = window();
    d.done(LinkDone::Shows(Shows::Stopped(Stopped { why: Stop::AskFirst, has_account: false, asks: Asks::Message(String::new()) })));
    assert!(d.on(LinkEvent::Ask).is_none(), "an empty message says nothing");
    d.on(LinkEvent::Typed(String::from("Ben from Example Ltd")));
    assert!(matches!(work(d.on(LinkEvent::Ask)), Some(LinkWork::Ask(message)) if message == "Ben from Example Ltd"));
    d.done(LinkDone::Asked);
    assert!(d.on(LinkEvent::Ask).is_none());
    assert!(matches!(work(d.on(LinkEvent::Again)), Some(LinkWork::Does(Does::Again))));
}

#[test]
fn a_picture_fits_into_the_window_and_a_small_one_stays_small() {
    assert_eq!(fits(960, 320), (480.0, 160.0));
    assert_eq!(fits(16, 16), (16.0, 16.0));
    assert_eq!(fits(0, 0), (1.0, 1.0));
}
