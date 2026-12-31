//! The page from the address of a storage to the first drive: what a button starts, and what it never starts.

use azlin_client::first::Fault as PickFault;

use super::*;

fn hex(digit: char) -> String {
    digit.to_string().repeat(96)
}

/// The text of a storage whose root key is made of `root`.
fn storage(root: char) -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", hex('3'), hex(root))
}

fn account(root: char) -> String {
    format!("{}&account={}", storage(root), "7".repeat(32))
}

fn nobody() -> KnownStorages {
    KnownStorages::new()
}

fn press(page: &mut StoragePage, event: StorageEvent) -> Option<StorageWork> {
    page.on(event, &nobody())
}

/// A page on which the storage of `text` is connected. This computer knew the storage before, so nobody was asked who runs it.
fn connected(text: &str, found: Found) -> StoragePage {
    let mut page = StoragePage::default();
    assert!(press(&mut page, StorageEvent::Pick(Event::Typed(text.to_string()))).is_none());
    let Some(StorageWork::Pick(Work::Meet(question), _, _)) = press(&mut page, StorageEvent::Pick(Event::Connect)) else {
        panic!("Connect asks who runs the storage");
    };
    let done = Done::Connected(question);
    assert!(page.done(StorageDone::Picked { done, found }).is_none());
    assert!(matches!(page.then, Then::Ask));
    page
}

fn shown() -> Shown {
    Shown {
        code: String::from("a code"),
        words: String::from("bama defo gihu jeka lomo nupa"),
    }
}

/// "New account", a name, and "Continue": what the worker gets.
fn sign_up(page: &mut StoragePage) -> (AccountKind, String) {
    assert!(press(page, StorageEvent::NewAccount).is_none(), "her name is asked for first");
    assert!(press(page, StorageEvent::Name(String::from(" Anna "))).is_none());
    let Some(StorageWork::SignUp { kind, name: Some(name) }) = press(page, StorageEvent::Named) else {
        panic!("the account is begun");
    };
    (kind, name.to_string())
}

/// The people whom she lets in later read her name in the list of the account. It cannot be changed, so it is asked for before the keys are drawn.
#[test]
fn a_new_account_has_the_name_that_was_typed() {
    let mut page = connected(&storage('5'), Found::Nothing);
    assert!(press(&mut page, StorageEvent::NewAccount).is_none());
    for (text, says) in [("  ", "azdrive-storage-name-empty"), ("a\u{202e}b", "azdrive-storage-name-hidden")] {
        press(&mut page, StorageEvent::Name(String::from(text)));
        assert!(press(&mut page, StorageEvent::Named).is_none(), "{text:?}");
        assert_eq!(page.error, Text::key(says));
    }
    press(&mut page, StorageEvent::Back);
    assert!(matches!(page.then, Then::Ask));
    assert_eq!(sign_up(&mut page), (AccountKind::Personal, String::from("Anna")));
}

/// Its first entry can be with the servers already, so another name would not count.
#[test]
fn an_account_that_was_begun_here_is_not_asked_for_a_name_again() {
    let mut page = connected(&storage('5'), Found::Begun);
    assert!(matches!(press(&mut page, StorageEvent::NewAccount), Some(StorageWork::SignUp { name: None, .. })));
    // Back from the paper the account has begun too.
    let mut page = connected(&storage('5'), Found::Nothing);
    sign_up(&mut page);
    page.done(StorageDone::Paper(Zeroizing::new(String::from("azlin-paper:1"))));
    press(&mut page, StorageEvent::Back);
    assert!(matches!(press(&mut page, StorageEvent::NewAccount), Some(StorageWork::SignUp { name: None, .. })));
}

/// Without the paper nobody brings the account back. So it is in the hands of the person before the servers hear of the account.
#[test]
fn an_account_is_opened_only_after_the_paper_was_kept() {
    let mut page = connected(&storage('5'), Found::Nothing);
    sign_up(&mut page);
    assert!(page.busy);
    page.done(StorageDone::Paper(Zeroizing::new(String::from("azlin-paper:1"))));
    assert!(press(&mut page, StorageEvent::Open).is_none(), "the paper is only on the screen");
    assert!(press(&mut page, StorageEvent::PaperKept).is_none());
    // The page asks first whether this storage takes money.
    assert!(matches!(press(&mut page, StorageEvent::Open), Some(StorageWork::Pay { work: PayWork::Look, .. })));
    assert!(press(&mut page, StorageEvent::Open).is_none(), "the second press of a double click");
    assert!(page.done(StorageDone::Pay(PayDone::NothingToPay)).is_none());
    assert!(matches!(page.next(), Some(StorageWork::Open(None))), "it takes none");
    assert!(page.next().is_none(), "it is opened once");
}

#[test]
fn a_failed_opening_can_be_tried_again_with_the_same_paper() {
    let mut page = connected(&storage('5'), Found::Nothing);
    page.then = Then::Paper {
        text: Zeroizing::new(String::from("azlin-paper:1")),
        kept: true,
    };
    assert!(press(&mut page, StorageEvent::Open).is_some());
    page.done(StorageDone::Pay(PayDone::NothingToPay));
    assert!(page.next().is_some());
    let said = |page: &StoragePage| match &page.then {
        Then::Paying(paying) => paying.error.clone(),
        other => panic!("the page of the payment: {other:?}"),
    };
    page.done(StorageDone::Failed(Text::key("azdrive-account-offline")));
    assert_eq!(said(&page), Text::key("azdrive-account-offline"));
    assert!(matches!(press(&mut page, StorageEvent::Open), Some(StorageWork::Open(None))));
    assert!(said(&page).is_empty());
}

/// Her brother runs the storage and has sent her a line with "&invite=". The secret goes with the account, or she only gets what the
/// storage gives to everybody.
#[test]
fn the_secret_of_an_invitation_goes_with_the_account() {
    let mut page = connected(&format!("{}&invite={}&kind=team", storage('5'), "c4".repeat(32)), Found::Nothing);
    // Her company begins with the rules of a company.
    assert_eq!(sign_up(&mut page).0, AccountKind::Team);
    page.busy = false;
    page.then = Then::Paper {
        text: Zeroizing::new(String::from("azlin-paper:1")),
        kept: true,
    };
    let Some(StorageWork::Open(Some(voucher))) = press(&mut page, StorageEvent::Open) else {
        panic!("the invitation is handed on");
    };
    assert_eq!(voucher.as_bytes(), &[0xc4; 32]);
}

/// The other computer shows a line with the account. One for another storage is refused here, before anybody is asked.
#[test]
fn the_line_of_the_other_computer_is_for_this_storage() {
    let mut page = connected(&storage('5'), Found::Nothing);
    assert!(matches!(press(&mut page, StorageEvent::Join), Some(StorageWork::Join)));
    page.done(StorageDone::Shown(shown()));

    for (line, says) in [
        (String::new(), "azdrive-storage-no-line"),
        (storage('5'), "azdrive-storage-no-line"),
        (account('6'), "azdrive-storage-other-line"),
    ] {
        press(&mut page, StorageEvent::Line(line.clone()));
        assert!(press(&mut page, StorageEvent::Continue).is_none(), "{line}");
        assert_eq!(page.error, Text::key(says), "{line}");
    }
    press(&mut page, StorageEvent::Line(format!(" {}\n", account('5'))));
    let Some(StorageWork::Hear(address)) = press(&mut page, StorageEvent::Continue) else {
        panic!("the right line is heard: {:?}", page.error);
    };
    assert_eq!(address.to_string(), account('5'));
}

/// The text that somebody sent named the account already, so there is no second line to copy.
#[test]
fn a_text_with_an_account_needs_no_line() {
    let mut page = connected(&account('5'), Found::Nothing);
    page.done(StorageDone::Shown(shown()));
    let Some(StorageWork::Hear(address)) = press(&mut page, StorageEvent::Continue) else {
        panic!("the account is known");
    };
    assert_eq!(address.to_string(), account('5'));
}

/// Back while nobody answers: the worker that still asks sees the flag, and the next question has a flag of its own.
#[test]
fn back_ends_the_question_and_not_the_next_one() {
    let mut page = StoragePage::default();
    press(&mut page, StorageEvent::Pick(Event::Typed(storage('5'))));
    let asks = |page: &mut StoragePage| match press(page, StorageEvent::Pick(Event::Connect)) {
        Some(StorageWork::Pick(Work::Meet(_), stop, _)) => stop,
        _ => panic!("Connect asks"),
    };
    let first = asks(&mut page);
    assert!(matches!(press(&mut page, StorageEvent::Pick(Event::Back)), Some(StorageWork::Pick(Work::Leave, ..))));
    let second = asks(&mut page);
    assert!(first.load(Ordering::SeqCst) && !second.load(Ordering::SeqCst));
    drop(page);
    assert!(second.load(Ordering::SeqCst), "the dialog was closed");
}

/// The folder for the storage could not be made. The page is back at its field and says why.
#[test]
fn without_a_folder_the_page_is_back_at_its_field() {
    let mut page = StoragePage::default();
    press(&mut page, StorageEvent::Pick(Event::Typed(storage('5'))));
    press(&mut page, StorageEvent::Pick(Event::Connect));
    page.done(StorageDone::Failed(Text::key("azdrive-account-no-folder")));
    assert!(matches!(page.picker.step(), Step::Choose));
    assert_eq!(page.error, Text::key("azdrive-account-no-folder"));
    assert!(press(&mut page, StorageEvent::Pick(Event::Connect)).is_some());
}

#[test]
fn an_account_that_was_begun_here_goes_on() {
    let page = connected(&storage('5'), Found::Begun);
    assert_eq!(page.note, Text::key("azdrive-storage-begun"));
}

/// Example: Anna removed the drive from the list on her only computer. The page finds the account, and one press brings the drive back.
#[test]
fn the_drives_of_an_account_that_is_here_can_be_shown_again() {
    let mut page = connected(&storage('5'), Found::Account(String::from("6f0c")));
    assert_eq!(page.note, Text::key("azdrive-storage-in-already"));
    let Some(StorageWork::Again(account)) = press(&mut page, StorageEvent::Again) else {
        panic!("the account of this computer is opened");
    };
    assert_eq!(account, "6f0c");

    let mut page = connected(&storage('5'), Found::Nothing);
    assert!(press(&mut page, StorageEvent::Again).is_none());
    assert!(!page.busy);
}

/// The drives file names the account and the space, and each drive has a name of its own.
#[test]
fn each_space_becomes_a_drive() {
    let drives = NewDrives {
        account: String::from("6f0c"),
        spaces: vec![
            (String::from("space-81ab"), String::from("81ab")),
            (String::from("space-92bc"), String::from("92bc")),
        ],
    };
    let entries = drives.entries("Nordlicht");
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["Nordlicht", "Nordlicht 2"]);
    assert_eq!(entries[1].space(), Some(("6f0c", "92bc")));
    assert_eq!(entries[1].id, "space-92bc");
}

/// A storage that was used here keeps its name. Another one, with another key, may not use it.
#[test]
fn only_the_other_storages_take_a_name() {
    let known: KnownStorages = [("aa", "Nordlicht"), ("bb", "Home")]
        .map(|(root, name)| (root.to_string(), name.to_string()))
        .into();
    assert_eq!(others_than("aa", &known), ["Home"]);
    assert_eq!(others_than("cc", &known), ["Nordlicht", "Home"]);
}

#[test]
fn a_text_that_is_no_storage_starts_nothing() {
    let mut page = StoragePage::default();
    press(&mut page, StorageEvent::Pick(Event::Typed(String::from("https://example.com"))));
    assert!(press(&mut page, StorageEvent::Pick(Event::Connect)).is_none());
    assert!(matches!(page.picker.fault(), Some(PickFault::Text(_))));
}

/// A person who has no camera types the paper by hand: each line of it begins a row, and no row is wider than the page.
#[test]
fn the_paper_is_printed_line_by_line() {
    let text = format!("azlin-paper:1\n{}\n{}\n7K3M-0QXZ", account('5'), hex('0'));
    let rows = crate::paper::rows_of(&text);
    assert_eq!(rows[0], "azlin-paper:1");
    assert_eq!(rows.last().map(String::as_str), Some("7K3M-0QXZ"));
    assert!(rows.iter().all(|row| row.chars().count() <= crate::paper::ONE_ROW_MAX), "{rows:?}");
    assert_eq!(rows.concat(), text.replace('\n', ""));
}

/// First the other computer reads the squares of this one, and then this one reads the line of the other. The camera is off on every other page.
#[test]
fn the_camera_is_on_only_while_the_line_is_asked_for() {
    let mut page = connected(&storage('5'), Found::Nothing);
    press(&mut page, StorageEvent::Camera);
    assert!(matches!(page.lens, Lens::Off));
    page.done(StorageDone::Shown(shown()));
    assert!(press(&mut page, StorageEvent::Camera).is_none());
    assert!(matches!(page.lens, Lens::On(_)));
    press(&mut page, StorageEvent::Line(storage('5')));
    assert!(matches!(page.lens, Lens::On(_)), "typing does not turn it off");
    press(&mut page, StorageEvent::Back);
    assert!(matches!((&page.then, &page.lens), (Then::Ask, Lens::Off)));
}
