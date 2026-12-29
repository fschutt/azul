//! The keyring as the storage layer sees it: one text per entry name, read and written from any
//! thread, errors that never show a secret.

use std::sync::Arc;

use crate::keyring::{AfterProof, GatedKeyring, KeyringError, KeyringGate, KeyringStore, MemoryKeyring};

#[test]
fn a_keyring_entry_reads_back_what_was_stored_and_debug_shows_no_secret() {
    let keyring = MemoryKeyring::new();
    assert_eq!(keyring.get("azul-storage/s3/d_1"), Ok(None));
    keyring.set("azul-storage/s3/d_1", "sesame").unwrap();
    assert_eq!(
        keyring.get("azul-storage/s3/d_1").unwrap().as_deref(),
        Some("sesame")
    );
    keyring.set("azul-storage/s3/d_1", "open").unwrap();
    assert_eq!(
        keyring.get("azul-storage/s3/d_1").unwrap().as_deref(),
        Some("open"),
        "a store replaces what was there"
    );
    keyring.delete("azul-storage/s3/d_1").unwrap();
    keyring
        .delete("azul-storage/s3/d_1")
        .expect("deleting an entry that is not there is no error");
    assert_eq!(keyring.get("azul-storage/s3/d_1"), Ok(None));
    keyring.set("azcloud/checkouts", "sesame").unwrap();
    let shown = format!("{keyring:?}");
    assert!(
        shown.contains("azcloud/checkouts") && !shown.contains("sesame"),
        "{shown}"
    );
}

#[test]
fn threads_share_one_keyring_behind_its_trait() {
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let keyring = keyring.clone();
            std::thread::spawn(move || keyring.set(&format!("entry-{i}"), "value").unwrap())
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    for i in 0..8 {
        assert_eq!(
            keyring.get(&format!("entry-{i}")).unwrap().as_deref(),
            Some("value")
        );
    }
}

#[test]
fn a_keyring_error_says_what_went_wrong() {
    assert!(KeyringError::Unavailable
        .to_string()
        .contains("no keyring"));
    assert!(KeyringError::Denied.to_string().contains("refused"));
    assert!(KeyringError::Failed(String::from("locked"))
        .to_string()
        .contains("locked"));
}

#[test]
fn the_azlin_apps_share_one_keyring_namespace_and_any_other_app_keeps_its_own() {
    use crate::keyring::KeyringNamespace;
    assert_eq!(KeyringNamespace::azlin_shared().as_str(), "io.azlin.shared");
    assert_eq!(
        KeyringNamespace::app().as_str(),
        "",
        "empty: the app's own id, which azul fills in"
    );
    assert_eq!(
        KeyringNamespace::named(" org.example.Editor ").as_str(),
        "org.example.Editor"
    );
}

/// A keyring that refuses `refused` (as the user's "No" to the system's prompt does) and counts
/// every read.
struct Refusing {
    inner: MemoryKeyring,
    refused: &'static str,
    reads: std::sync::atomic::AtomicUsize,
}

impl KeyringStore for Refusing {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if key == self.refused {
            return Err(KeyringError::Denied);
        }
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.inner.delete(key)
    }
}

fn refusing(refused: &'static str) -> Refusing {
    let inner = MemoryKeyring::new();
    inner.set("a", "1").unwrap();
    inner.set("c", "3").unwrap();
    Refusing {
        inner,
        refused,
        reads: std::sync::atomic::AtomicUsize::new(0),
    }
}

fn keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// "Unlock drives": one round reads every drive's entry, one after the other, and the user's
/// first "No" ends it - the entries after it answer Denied unread, so a refusal is never
/// followed by one more prompt per drive.
#[test]
fn a_round_that_asks_reads_each_entry_once_and_ends_at_the_first_refusal() {
    use crate::keyring::{read_entries, Asking};
    let keyring = refusing("b");
    let answers = read_entries(&keyring, &keys(&["a", "b", "c", "missing"]), Asking::User);
    let names: Vec<&str> = answers.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(names, ["a", "b", "c", "missing"], "one answer per entry, in order");
    assert_eq!(answers[0].1, Ok(Some(String::from("1"))));
    assert_eq!(answers[1].1, Err(KeyringError::Denied));
    assert_eq!(answers[2].1, Err(KeyringError::Denied), "not read after the refusal");
    assert_eq!(answers[3].1, Err(KeyringError::Denied));
    assert_eq!(keyring.reads.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// Background work reads quietly - no read can raise a prompt - so a quiet round reads every
/// entry: one that would need the user does not hold back the drives that need nobody.
#[test]
fn a_quiet_round_reads_every_entry_even_after_a_refusal() {
    use crate::keyring::{read_entries, Asking};
    let keyring = refusing("a");
    let answers = read_entries(&keyring, &keys(&["a", "c", "missing"]), Asking::Never);
    assert_eq!(answers[0].1, Err(KeyringError::Denied));
    assert_eq!(answers[1].1, Ok(Some(String::from("3"))));
    assert_eq!(answers[2].1, Ok(None), "an entry that is not there");
    assert_eq!(keyring.reads.load(std::sync::atomic::Ordering::SeqCst), 3);
}

/// The gate of an app's keyring: closed at the start, it turns every operation away before the
/// keyring behind it sees one, and it counts what it turned away.
#[test]
fn a_closed_gate_never_reaches_the_keyring_behind_it() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let keyring = GatedKeyring::new(counting.clone(), gate.clone());
    assert_eq!(keyring.get("a"), Err(KeyringError::Deferred));
    assert_eq!(keyring.set("a", "1"), Err(KeyringError::Deferred));
    assert_eq!(keyring.delete("a"), Err(KeyringError::Deferred));
    assert_eq!(counting.operations(), 0, "no operation reached the keyring");
    assert_eq!(gate.refused(), 3);
    assert_eq!(gate.admitted(), 0);
    assert!(!gate.is_open());
    assert_eq!(gate.opened_by(), None);
}

/// The person's first action opens the gate for every clone of it; opening again is no news, so
/// the background work that waited starts once.
#[test]
fn an_open_gate_lets_every_operation_through_and_opens_once() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let one = GatedKeyring::new(counting.clone(), gate.clone());
    let two = GatedKeyring::new(counting.clone(), gate.clone());
    assert!(gate.open("unlock"), "the first call opens it");
    assert!(!gate.open("sync now"), "a later call is no news");
    assert_eq!(gate.opened_by(), Some("unlock"), "the first action stays the reason");
    one.set("a", "1").unwrap();
    assert_eq!(two.get("a").unwrap().as_deref(), Some("1"));
    two.delete("a").unwrap();
    assert_eq!(counting.counts(), (1, 1, 1));
    assert_eq!(gate.admitted(), 3);
    assert_eq!(gate.refused(), 0);
}

/// A program whose whole run is one action (a command line tool, a test) has no closed phase.
#[test]
fn a_gate_made_open_for_an_action_is_open_at_once() {
    use crate::keyring::KeyringGate;
    let gate = KeyringGate::opened_for("command line");
    assert!(gate.is_open());
    assert_eq!(gate.opened_by(), Some("command line"));
    assert!(!gate.open("again"));
}

/// A hold is a lock file of this user, not a keyring operation: it is neither counted nor turned
/// away.
#[test]
fn a_hold_is_not_a_keyring_operation() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let gate = KeyringGate::closed();
    let keyring = GatedKeyring::new(CountingKeyring::new(), gate.clone());
    let _held = keyring.hold("azul-storage/entry/a").unwrap();
    assert_eq!(gate.refused(), 0);
    assert_eq!(gate.admitted(), 0);
}

#[test]
fn the_deferred_error_says_it_is_no_answer_of_the_system() {
    let said = KeyringError::Deferred.to_string();
    assert!(said.contains("not opened yet"), "{said}");
}

/// The keyring of what the person does opens the gate with its first operation; the one of what
/// runs by itself never does, and waits at a closed gate.
#[test]
fn the_keyring_of_the_person_opens_the_gate_and_the_one_of_a_timer_never_does() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let person = GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a click");
    let timer = GatedKeyring::new(counting.clone(), gate.clone());

    assert_eq!(timer.get("a"), Err(KeyringError::Deferred));
    assert!(!gate.is_open(), "a timer's operation opens nothing");
    assert_eq!(counting.operations(), 0);

    person.set("a", "1").unwrap();
    assert!(gate.is_open(), "the person's first operation opens it");
    assert_eq!(gate.opened_by(), Some("a click"));
    assert_eq!(timer.get("a").unwrap().as_deref(), Some("1"), "and the timer's keyring follows");
    assert_eq!(counting.counts(), (1, 1, 0));
}

/// A job that still runs after a sign-out holds the keyring of the person. Its next operation does
/// not open the gate again; the press of "Sign in" does.
#[test]
fn a_running_job_cannot_open_the_gate_that_a_sign_out_closed() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let person = GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a click");
    person.set("a", "1").unwrap();
    assert!(gate.close());
    assert_eq!(person.get("a"), Err(KeyringError::Deferred));
    assert_eq!(person.set("a", "2"), Err(KeyringError::Deferred));
    assert_eq!(person.delete("a"), Err(KeyringError::Deferred));
    assert!(!gate.is_open(), "no operation opened it");
    assert_eq!(counting.counts(), (0, 1, 0), "and none reached the keyring");
    assert!(gate.open("log in"));
    assert_eq!(person.get("a").unwrap().as_deref(), Some("1"));
}

/// The keyring of one session is dead after the sign-out, also when somebody signed in again: the
/// job of the first session cannot use the second one.
#[test]
fn the_keyring_of_an_ended_session_stays_shut_after_the_next_sign_in() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let shared: Arc<dyn KeyringStore> =
        Arc::new(GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a click"));
    let first = gate.for_this_session(shared.clone());
    first.set("a", "1").unwrap();
    assert_eq!(gate.opened_by(), Some("a click"), "a job of the running session opens the gate");
    gate.close();
    assert_eq!(first.get("a"), Err(KeyringError::Deferred));
    gate.open("log in");
    let second = gate.for_this_session(shared);
    assert_eq!(first.get("a"), Err(KeyringError::Deferred));
    assert_eq!(first.set("a", "2"), Err(KeyringError::Deferred));
    assert_eq!(first.delete("a"), Err(KeyringError::Deferred));
    assert_eq!(counting.counts(), (0, 1, 0), "nothing of the old job reached the keyring");
    assert_eq!(second.get("a").unwrap().as_deref(), Some("1"));
}

/// A sign-out on a gate nobody opened ends the session all the same: a job that has not reached for
/// a credential yet does not open it later.
#[test]
fn a_sign_out_before_the_first_operation_ends_the_session_too() {
    use crate::keyring::{CountingKeyring, GatedKeyring, KeyringGate};
    let gate = KeyringGate::closed();
    let shared: Arc<dyn KeyringStore> =
        Arc::new(GatedKeyring::new(CountingKeyring::new(), gate.clone()).opening_for("a click"));
    let job = gate.for_this_session(shared);
    assert!(!gate.close(), "it was closed");
    assert_eq!(job.get("a"), Err(KeyringError::Deferred));
    assert!(!gate.is_open());
}

const SSH: &str = "azlin-workspace-ssh-web-1";
const ACCOUNT: &str = "azlin-workspace-account";
const ANOTHER_ACCOUNT: &str = "azlin-workspace-account-0123";

/// A keyring with the login of a server and two account keys, made for the session of `gate` that runs now.
fn of_a_person(gate: &KeyringGate, inner: &Arc<MemoryKeyring>) -> GatedKeyring<Arc<MemoryKeyring>> {
    for entry in [SSH, ACCOUNT, ANOTHER_ACCOUNT] {
        inner.set(entry, "sesame").unwrap();
    }
    GatedKeyring::new(inner.clone(), gate.clone())
        .opening_for("a click")
        .of_this_session()
}

/// Somebody leaves while his work runs: the work has the login of the server, nobody gets the key of an account, and it ends for good.
#[test]
fn work_of_somebody_who_left_goes_on_without_the_key_of_the_account() {
    let gate = KeyringGate::opened_for("log in");
    let inner = Arc::new(MemoryKeyring::new());
    let his = of_a_person(&gate, &inner);
    assert!(his.get(SSH).is_ok() && his.get(ACCOUNT).is_ok());
    assert!(gate.leave());
    assert!(!gate.is_open());
    assert_eq!(his.get(SSH).unwrap().as_deref(), Some("sesame"));
    for account in [ACCOUNT, ANOTHER_ACCOUNT] {
        assert_eq!(his.get(account), Err(KeyringError::Deferred), "also when it was read before");
        assert_eq!(his.set(account, "x"), Err(KeyringError::Deferred));
        assert_eq!(his.delete(account), Err(KeyringError::Deferred));
    }
    assert!(!gate.is_open(), "work opens the gate for nobody");
    // whoever is here now has a session of his own, and the gate is closed in it
    let next = of_a_person(&gate, &inner);
    assert_eq!(next.get(SSH), Err(KeyringError::Deferred));
    gate.open("log in");
    assert!(next.get(SSH).is_ok() && next.get(ACCOUNT).is_ok());
    assert_eq!(his.get(ACCOUNT), Err(KeyringError::Deferred), "the sign-in of somebody else is not his");
    assert!(his.get(SSH).is_ok());
    gate.work_is_over();
    assert_eq!(his.get(SSH), Err(KeyringError::Deferred));
    assert!(next.get(SSH).is_ok());
}

/// What the work of somebody who left reads is not remembered for whoever signs in next, and what it writes is not hidden from him.
#[test]
fn work_of_somebody_who_left_puts_nothing_into_the_memory_of_the_next_one() {
    let gate = KeyringGate::opened_for("log in");
    let inner = Arc::new(MemoryKeyring::new());
    let his = of_a_person(&gate, &inner);
    assert!(gate.leave());
    let next = of_a_person(&gate, &inner);
    gate.open("log in");
    assert!(his.get(SSH).is_ok());
    inner.set(SSH, "asked anew").unwrap();
    assert_eq!(next.get(SSH).unwrap().as_deref(), Some("asked anew"), "the keyring is asked, and not the memory");
    his.set(SSH, "made by the work").unwrap();
    assert_eq!(next.get(SSH).unwrap().as_deref(), Some("made by the work"));
    his.delete(SSH).unwrap();
    assert_eq!(next.get(SSH), Ok(None));
}

/// A sign-out leaves no work, and neither does a gate that nobody had opened.
#[test]
fn only_an_open_session_leaves_work_behind() {
    let inner = Arc::new(MemoryKeyring::new());
    let gate = KeyringGate::opened_for("log in");
    let his = of_a_person(&gate, &inner);
    gate.close();
    assert_eq!(his.get(SSH), Err(KeyringError::Deferred));
    assert!(!gate.leave(), "it was closed");
    assert_eq!(his.get(SSH), Err(KeyringError::Deferred));
    let gate = KeyringGate::closed();
    let his = of_a_person(&gate, &inner);
    assert!(!gate.leave());
    assert_eq!(his.get(SSH), Err(KeyringError::Deferred));
    // the strict keyring of a session has no work either
    let gate = KeyringGate::opened_for("log in");
    let strict = gate.for_this_session(inner);
    assert!(strict.get(SSH).is_ok() && gate.leave());
    assert_eq!(strict.get(SSH), Err(KeyringError::Deferred));
}

/// The keyring of the question who the person is, for the session of `gate` that runs now.
fn of_the_question(gate: &KeyringGate, inner: &Arc<MemoryKeyring>) -> GatedKeyring<Arc<MemoryKeyring>> {
    GatedKeyring::new(inner.clone(), gate.for_proof()).of_this_session()
}

/// Somebody pressed "Log in" and is asked for the password of the computer. The question reads the key of the account. The rest of the program
/// gets nothing, also not a keyring that opens the gate by itself, and a press of something else opens nothing. The answer does.
#[test]
fn while_the_person_is_asked_only_the_question_reaches_the_keyring() {
    let gate = KeyringGate::closed();
    let inner = Arc::new(MemoryKeyring::new());
    let window = of_a_person(&gate, &inner);
    let timer = GatedKeyring::new(inner.clone(), gate.clone());
    gate.open_for_proof("log in");
    let question = of_the_question(&gate, &inner);
    assert_eq!(question.get(ACCOUNT).unwrap().as_deref(), Some("sesame"));
    for entry in [SSH, ACCOUNT] {
        assert_eq!(window.get(entry), Err(KeyringError::Deferred));
        assert_eq!(window.set(entry, "x"), Err(KeyringError::Deferred));
        assert_eq!(window.delete(entry), Err(KeyringError::Deferred));
        assert_eq!(timer.get(entry), Err(KeyringError::Deferred));
    }
    assert!(!gate.open("read the saved keys"), "a press is no answer");
    assert!(!gate.is_open());
    assert_eq!(gate.opened_by(), None);
    assert_eq!(window.get(SSH), Err(KeyringError::Deferred));

    assert_eq!(gate.proven(), AfterProof::Opened);
    assert_eq!(gate.opened_by(), Some("log in"));
    assert!(window.get(SSH).is_ok() && timer.get(SSH).is_ok());
}

/// "Cancel", and then the right password in the dialog that was still on the screen: the gate stays closed, also when somebody else is asked by
/// then, and the keyring of the first question is shut for good.
#[test]
fn an_answer_after_the_gate_was_closed_opens_nothing() {
    let gate = KeyringGate::closed();
    let inner = Arc::new(MemoryKeyring::new());
    let window = of_a_person(&gate, &inner);
    gate.open_for_proof("log in");
    let first = of_the_question(&gate, &inner);
    assert!(first.get(ACCOUNT).is_ok());
    assert!(!gate.close(), "it was never open");
    assert_eq!(gate.proven(), AfterProof::TooLate);
    assert!(!gate.is_open());
    assert_eq!(window.get(SSH), Err(KeyringError::Deferred));
    gate.open_for_proof("log in");
    assert_eq!(first.get(ACCOUNT), Err(KeyringError::Deferred));
    assert!(of_the_question(&gate, &inner).get(ACCOUNT).is_ok());
    // whoever goes away before the answer leaves no work that goes on
    assert!(!gate.leave());
    assert_eq!(first.get(SSH), Err(KeyringError::Deferred));
}

/// The system asks for the key of the account, and the person is gone when the answer comes.
#[test]
fn a_key_that_arrives_after_the_person_left_is_not_handed_out() {
    struct LeavesMeanwhile(KeyringGate);
    impl KeyringStore for LeavesMeanwhile {
        fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
            self.0.leave();
            Ok(Some(String::from("sesame")))
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
            Ok(())
        }
        fn delete(&self, _key: &str) -> Result<(), KeyringError> {
            Ok(())
        }
    }
    for (entry, expected) in [(ACCOUNT, Err(KeyringError::Deferred)), (SSH, Ok(Some(String::from("sesame"))))] {
        let gate = KeyringGate::opened_for("log in");
        let his = GatedKeyring::new(LeavesMeanwhile(gate.clone()), gate).of_this_session();
        assert_eq!(his.get(entry), expected, "{entry}");
    }
}

/// A keyring whose read ends the session, as a sign-out while the system asks the person does.
struct ClosesMeanwhile(crate::keyring::KeyringGate);

impl KeyringStore for ClosesMeanwhile {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        self.0.close();
        Ok(Some(String::from("sesame")))
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Ok(())
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Ok(())
    }
}

#[test]
fn a_secret_read_while_the_session_ended_is_not_handed_out() {
    let gate = crate::keyring::KeyringGate::opened_for("a click");
    let job = gate.for_this_session(Arc::new(ClosesMeanwhile(gate.clone())));
    assert_eq!(job.get("a"), Err(KeyringError::Deferred));
}

/// A system that counts how often it is asked.
#[derive(Default)]
struct Counted(MemoryKeyring, std::sync::atomic::AtomicUsize);

impl KeyringStore for Counted {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.0.get(key)
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.0.set(key, secret)
    }
    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.0.delete(key)
    }
}

#[test]
fn the_system_is_asked_once_in_a_run_for_a_key_that_never_changes() {
    let gate = KeyringGate::opened_for("a test");
    let keyring = GatedKeyring::new(Counted::default(), gate.clone());
    let asked = || keyring.inner().1.load(std::sync::atomic::Ordering::SeqCst);
    keyring.inner().0.set("azlin-workspace-account", "key").unwrap();
    for _ in 0..3 {
        assert_eq!(keyring.get("azlin-workspace-account").unwrap().as_deref(), Some("key"));
    }
    assert_eq!(asked(), 1);
    assert!(!format!("{gate:?}").contains("key\""), "nothing prints it");
    // a token that another program may have used up is read each time
    keyring.inner().0.set("azul-storage/s3/d_1", "token").unwrap();
    for _ in 0..3 {
        assert_eq!(keyring.get("azul-storage/s3/d_1").unwrap().as_deref(), Some("token"));
    }
    assert_eq!(asked(), 4);
    // a new one is known, a removed one is not
    keyring.set("azlin-workspace-account", "new").unwrap();
    assert_eq!(keyring.get("azlin-workspace-account").unwrap().as_deref(), Some("new"));
    keyring.delete("azlin-workspace-account").unwrap();
    assert_eq!(keyring.get("azlin-workspace-account").unwrap(), None);
}

#[test]
fn a_sign_out_forgets_what_was_read() {
    let gate = KeyringGate::opened_for("a test");
    let keyring = GatedKeyring::new(Counted::default(), gate.clone());
    keyring.inner().0.set("azlin-workspace-account", "key").unwrap();
    assert!(keyring.get("azlin-workspace-account").unwrap().is_some());
    gate.close();
    assert_eq!(keyring.get("azlin-workspace-account"), Err(KeyringError::Deferred));
    gate.open("the next sign-in");
    keyring.inner().0.delete("azlin-workspace-account").unwrap();
    assert_eq!(keyring.get("azlin-workspace-account").unwrap(), None, "the system is asked again");
}
