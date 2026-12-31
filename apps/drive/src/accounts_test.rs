//! The seat of an account: it is opened once, a closing counts from the moment in which the window asked for it, and new keys come right after
//! somebody was taken out.

use std::sync::{atomic::AtomicUsize, Barrier};

use azcloud_kit::devices::{AccountAddress, AzlinText, KeysLeft, KeysNow, SpaceKeyNow};
use azlin_wire::claimed::Claimed;

use super::*;

/// A device that counts how often it was closed. Its rounds for the keys go well, or as `plans` says.
#[derive(Clone, Default)]
struct Fake {
    closed: Arc<AtomicUsize>,
    plans: Arc<Mutex<Option<Fault>>>,
}

impl Closes for Fake {
    fn close(self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }

    fn look(&self) -> Result<(), NotOpen> {
        Ok(())
    }

    fn keep_paid(&self) -> std::time::Duration {
        std::time::Duration::MAX
    }

    fn key_round(&self) -> KeyRound {
        let plans = locked(&self.plans).clone().map_or(Ok(SpaceKeyNow::Good), Err);
        KeyRound {
            account: Ok(KeysNow::Good),
            spaces: BTreeMap::from([(PLANS, plans)]),
        }
    }
}

impl Fake {
    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }

    /// The thread that closes it is another one.
    fn is_closed_soon(&self) -> bool {
        (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            self.closed() == 1
        })
    }
}

const PLANS: azlin_seams::SpaceId = azlin_seams::SpaceId::from_bytes([8; 16]);

/// Waits until the thread of the account has made a round after which this holds.
fn soon(seat: &Seat<Fake>, holds: impl Fn(KeysLeft<'_>) -> bool) -> bool {
    (0..500).any(|_| {
        thread::sleep(Duration::from_millis(10));
        locked(&seat.keys).as_ref().is_some_and(|round| holds(round.left(PLANS)))
    })
}

/// Anna removes a stolen laptop in the window, and the storage does not answer when the new keys are made. RED when nothing asks for them, when the
/// window does not say that they are due, and when it says so after they were made.
#[test]
fn after_a_take_out_in_the_window_every_space_has_a_new_key() {
    let seat = Arc::new(Seat::new());
    let device = Fake::default();
    *locked(&device.plans) = Some(Fault::NoAnswer(NotDone::NoNode(NoLink::Silent)));
    seat.open(|| Ok(device.clone())).expect("it opens");
    seat.makes_new_keys();
    assert!(soon(&seat, |left| matches!(left, KeysLeft::NoAnswer(_))), "nobody says that keys are due");
    *locked(&device.plans) = None;
    seat.makes_new_keys();
    assert!(soon(&seat, |left| left == KeysLeft::Nothing), "the keys are made, and the window still says otherwise");
}

/// What was said of an account is over when it is locked. The next one that opens it hears of the next round.
#[test]
fn a_closed_account_says_nothing_of_its_keys() {
    let seat = Arc::new(Seat::new());
    let device = Fake::default();
    *locked(&device.plans) = Some(Fault::NotConfirmed);
    seat.makes_new_keys();
    seat.open(|| Ok(device.clone())).expect("it opens");
    seat.makes_new_keys();
    assert!(soon(&seat, |left| matches!(left, KeysLeft::Alarm(_))));
    seat.close();
    assert!(device.is_closed_soon());
    // The thread that closes it still holds the seat for a moment.
    drop(locked(&seat.held));
    assert_eq!(*locked(&seat.keys), None);
}

#[test]
fn two_drives_of_one_account_share_it() {
    let seat = Arc::new(Seat::new());
    let made = Fake::default();
    let (_, first) = seat.open(|| Ok(made.clone())).expect("it opens");
    let (_, second) = seat.open(|| panic!("a second one was opened")).expect("it is open");
    assert_eq!(first, second);
    assert_eq!(made.closed(), 0);
}

/// Example: Lock, and at once Unlock. The thread that closes the account may come later than the worker that opens it.
#[test]
fn an_account_that_was_closed_is_not_handed_out_again() {
    let seat = Arc::new(Seat::new());
    let old = Fake::default();
    let (_, before) = seat.open(|| Ok(old.clone())).expect("it opens");
    seat.close();
    let new = Fake::default();
    let (_, after) = seat.open(|| Ok(new.clone())).expect("it opens again");
    assert_ne!(before, after);
    assert!(old.is_closed_soon(), "the old one was left open, and its folder with it");
    thread::sleep(Duration::from_millis(50));
    assert_eq!((old.closed(), new.closed()), (1, 0), "the closing took the new one");
}

/// Example: Lock while the account is still opening. What comes out is of the turn before, so the window does not take it.
#[test]
fn a_lock_during_the_opening_counts() {
    let seat = Arc::new(Seat::<Fake>::new());
    let made = Fake::default();
    let meets = Arc::new(Barrier::new(2));
    let worker = {
        let (seat, made, meets) = (Arc::clone(&seat), made.clone(), Arc::clone(&meets));
        thread::spawn(move || {
            let opened = seat.open(|| {
                meets.wait();
                meets.wait();
                Ok(made)
            });
            opened.map(|(_, turn)| turn)
        })
    };
    meets.wait();
    seat.close();
    meets.wait();
    let turn = worker.join().expect("the worker ends").expect("it opened");
    assert_ne!(turn, seat.turn.load(Ordering::SeqCst), "the window would take a drive of a locked account");
    assert!(made.is_closed_soon());
}

#[test]
fn one_that_did_not_open_is_tried_again() {
    let seat = Arc::new(Seat::new());
    let offline = NotOpen::Later(Text::key("azdrive-account-offline"));
    let failed = offline.clone();
    assert_eq!(seat.open(|| Err::<Fake, _>(failed)).map(|(_, turn)| turn), Err(offline));
    assert!(seat.open(|| Ok(Fake::default())).is_ok());
}

/// A keychain that would have to ask is no error: the drive waits for Unlock. A "No" of the person ends the round.
#[test]
fn the_keychain_decides_who_is_asked() {
    let of = |why| NotOpen::from(Fault::Keychain(why));
    for quiet in [KeyringError::Deferred, KeyringError::NotAsked] {
        assert_eq!(of(quiet), NotOpen::NeedsUser);
    }
    for no in [KeyringError::Denied, KeyringError::Closed, KeyringError::WrongPassword, KeyringError::LockedOut] {
        assert_eq!(of(no), NotOpen::Refused);
    }
    assert!(matches!(of(KeyringError::Failed(String::from("odd"))), NotOpen::Stays(_)));
}

/// A computer that was taken out does not knock at the servers every minute.
/// Example: Bob's invitation was used by somebody else. "The storage does not answer" would let him wait for ever.
#[test]
fn a_storage_that_takes_no_new_account_says_why() {
    let forbidden = |why| Claimed::of(Refusal::Forbidden(Forbidden { why: WhyForbidden::NewAccount { why } }));
    for (why, says) in [
        (WhyNoAccount::NobodyPaid, "azdrive-account-not-paid"),
        (WhyNoAccount::InvitationUnknown, "azdrive-account-invite-unknown"),
        (WhyNoAccount::InvitationUsed, "azdrive-account-invite-used"),
        (WhyNoAccount::InvitationOver, "azdrive-account-invite-over"),
    ] {
        for answer in [NotDone::Refused(forbidden(why)), NotDone::NoNode(NoLink::Refused(forbidden(why)))] {
            assert_eq!(NotOpen::from(Fault::NoAnswer(answer)), NotOpen::Stays(Text::key(says)));
        }
    }
    // What only a person can end is not tried again and again, and what ends by itself is.
    assert!(matches!(NotOpen::from(Fault::NoAnswer(NotDone::NoRightAnyMore)), NotOpen::Stays(_)));
    let offline = NotOpen::from(Fault::NoAnswer(NotDone::NoNode(NoLink::Silent)));
    assert_eq!(offline, NotOpen::Later(Text::key("azdrive-account-offline")));
    assert_eq!(NotOpen::from(Fault::NoSpaceKnown), NotOpen::Later(Text::key("azdrive-account-no-space")));
}

#[test]
fn a_computer_that_was_taken_out_is_told_once() {
    use azlin_session::Ended;
    assert!(matches!(NotOpen::from(Fault::SignedOut(Ended::TakenOut)), NotOpen::Stays(_)));
    assert!(matches!(NotOpen::from(Fault::InUse), NotOpen::Later(_)));
    let alarm = NotOpen::from(Fault::NotConfirmed);
    assert_eq!(alarm.text().map(|text| text.keys()), Some(vec!["azdrive-account-alarm"]));
}

/// A keyring that keeps nothing: these tests look only at folders.
struct NoKeys;

impl KeyringStore for NoKeys {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Ok(None)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Ok(())
    }
}

fn storage() -> StorageAddress {
    let hex = |digit: &str| digit.repeat(96);
    let text = format!("azlin://203.0.113.7:12611/{}?map={}", hex("3"), hex("5"));
    match AzlinText::read(&text).expect("the text of a storage") {
        AzlinText::Storage(address) => address,
        AzlinText::Account(AccountAddress { storage, .. }) => storage,
        AzlinText::Person(_) | AzlinText::Invited(_) => panic!("an invitation"),
        AzlinText::App(_) => panic!("a text for an app"),
    }
}

fn no_keys() -> Arc<dyn KeyringStore> {
    Arc::new(NoKeys)
}

#[test]
fn an_account_that_is_not_here_says_so() {
    let room = azlin_testroom::Room::new("accounts");
    let accounts = Accounts::beside(Some(&room.path().join("drives.json")));
    let gone = accounts.device("6f0c", &no_keys()).map(|_| ());
    assert_eq!(gone, Err(NotOpen::Stays(Text::key("azdrive-account-gone"))));
}

/// The person looks at a storage and says no: the next one that she looks at begins in a new folder, and none is left behind.
#[test]
fn a_try_that_ended_leaves_no_folder() {
    let room = azlin_testroom::Room::new("accounts");
    let accounts = Accounts::beside(Some(&room.path().join("drives.json")));
    let first = accounts.folder_for_new(&storage(), &no_keys()).expect("a folder");
    let second = accounts.folder_for_new(&storage(), &no_keys()).expect("another folder");
    let root = room.path().join(DIR);
    assert!(root.join("1").is_dir() && root.join("2").is_dir());
    first.give_back();
    second.give_back();
    assert_eq!(fs::read_dir(&root).expect("the folder of the accounts").count(), 0);
}

/// A run that keeps nothing opens no account, and says why.
#[test]
fn without_a_place_for_it_there_is_no_account() {
    let accounts = Accounts::beside(None);
    let why = accounts.folder_for_new(&storage(), &no_keys()).map(|_| ());
    assert_eq!(why, Err(NotOpen::Stays(Text::key("azdrive-account-no-folder"))));
}

/// Example: the last drive of an account is removed while one of its servers is silent. The status line of the other drives says nothing of it.
#[test]
fn an_account_that_closed_says_nothing_of_its_servers() {
    use azlin_client::{Listener, Looked};
    use azlin_contract::silent::{Miss, News, Verdict};
    let accounts = Accounts::beside(None);
    let nobody = || Looked {
        servers: BTreeMap::new(),
        news: vec![News::NobodyAnswers(Miss::NoAnswer)],
        verdict: Verdict::NobodyAnswers(Miss::NoAnswer),
    };
    for account in ["6f0c", "81ab"] {
        // As a worker opens it: the seat first, then the board.
        drop(accounts.seat(account));
        let board = accounts.boards().open(account);
        board.looked(nobody());
    }
    accounts.keep_only(&BTreeSet::from(["81ab"]));
    let boards = accounts.boards();
    assert!(boards.standing("6f0c").is_none());
    assert!(boards.standing("81ab").is_some());
    let told: Vec<String> = boards.take_news().into_iter().map(|(account, _)| account).collect();
    assert_eq!(told, ["81ab"]);
}
