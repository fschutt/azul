//! X-DELTA-STRUCT-KIT-8: the keychain's seal is a compare-and-set as far as a key store can be one.
//! A key store has a read, a write and a removal and nothing atomic, so a witness LOOKS AGAIN:
//! [`replace`] reads the secret once more and refuses when its digest is not the one the read had
//! (the lost update of two azctl that both read a list and both wrote it back), and [`create`]
//! reads once more and refuses a secret another run made since the read that decided to create.
//! What the second look cannot close is in the seal's notes (keychain.rs) and not claimed here.
//!
//! [`Racing`] is the second azctl: a key store whose other writer acts right after one read of one
//! item answered, which is where a read-modify-write is open. The tests of the sites
//! (`approvers_tests.rs`, `map_tests.rs`) use it through the production functions.

use azlin_proto::placement::fixture;
use std::sync::{Arc, Mutex};

use super::tests::{Counting, LOCKED};
use super::*;

/// What the other writer does when its read has been answered: sets these items.
struct Race {
    after_read_of: String,
    then_set: Vec<(String, String)>,
}

/// A key store with a second writer: [`Racing::then_another_run_sets`] makes the next read of an
/// item be followed by that writer's writes, before the reader's next call.
pub(crate) struct Racing {
    inner: Counting,
    race: Mutex<Option<Race>>,
}

impl Racing {
    pub(crate) fn new() -> Arc<Racing> {
        Arc::new(Racing {
            inner: Counting::default(),
            race: Mutex::new(None),
        })
    }

    /// What is stored as `name`, looked at without a read that counts, fails or races.
    pub(crate) fn held(&self, name: &str) -> Option<String> {
        self.inner.held(name)
    }

    /// How many stores and removals it took, the other writer's included.
    pub(crate) fn writes(&self) -> usize {
        self.inner.writes()
    }

    /// How many times the owner was asked to unlock a signing key.
    pub(crate) fn confirms(&self) -> usize {
        self.inner.confirms()
    }

    /// Reads of `name` fail from now on while every other item reads on (`None`: they work again).
    pub(crate) fn lock_up_item(&self, name: Option<&str>) {
        self.inner.lock_up_item(name);
    }

    /// Stores `value` as `name` as another run would, without the reader's keyring.
    pub(crate) fn store(&self, name: &str, value: &str) {
        self.inner.set(name, value).expect("the double takes it");
    }

    /// Removes `name` as another run would.
    pub(crate) fn unstore(&self, name: &str) {
        self.inner.delete(name).expect("the double takes it");
    }

    /// The next read of `after_read_of` answers as it would, and then another run stores `value`
    /// as `name`: the reader's write comes after a change it did not see.
    pub(crate) fn then_another_run_sets(&self, after_read_of: &str, name: &str, value: &str) {
        *self.race.lock().unwrap() = Some(Race {
            after_read_of: after_read_of.to_string(),
            then_set: vec![(name.to_string(), value.to_string())],
        });
    }

    /// The run's own view of this store: a keyring in front of it, the way a run has one.
    pub(crate) fn io(self: &Arc<Self>) -> crate::Io {
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_keyring(Arc::new(Keyring::new(self.clone())))
    }
}

impl KeyStore for Racing {
    fn get(&self, name: &str) -> Option<String> {
        self.read(name).ok().flatten()
    }

    fn read(&self, name: &str) -> Result<Option<String>, String> {
        let answer = self.inner.read(name);
        let race = {
            let mut waiting = self.race.lock().unwrap();
            if waiting.as_ref().is_some_and(|r| r.after_read_of == name) {
                waiting.take()
            } else {
                None
            }
        };
        for (other, value) in race.into_iter().flat_map(|r| r.then_set) {
            self.inner.set(&other, &value).expect("the double takes it");
        }
        answer
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.inner.set(name, value)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.inner.delete(name)
    }

    fn confirm(&self, reason: &str) -> Result<(), String> {
        self.inner.confirm(reason)
    }
}

/// The reader reads a secret, another run changes it, the reader writes: before, `replace` wrote
/// over the other run's change (the lost update of `keep_paired`); now it refuses, says what
/// changed, and writes nothing.
#[test]
fn x_delta_struct_kit_8_replace_refuses_a_secret_that_changed_since_it_was_read_and_writes_nothing()
{
    let store = Racing::new();
    store.store("trial/list", "phone-1");
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Found(value, there) = seen("trial/list", "the list").unwrap() else {
        panic!("it is stored");
    };
    assert_eq!(value, "phone-1");
    // another azctl pairs a phone between this run's read and its write
    store.store("trial/list", "phone-1,phone-2");
    let writes = store.writes();
    let why = replace(&there, "trial/list", "phone-1,phone-3").unwrap_err();
    assert!(
        why.contains("trial/list changed in the key store since it was read"),
        "{why}"
    );
    assert_eq!(
        store.held("trial/list").as_deref(),
        Some("phone-1,phone-2"),
        "the other run's phone is not lost"
    );
    assert_eq!(store.writes(), writes, "nothing was written");
}

/// A secret that is as it was read is written over, as before, and the proof that `put` hands back
/// can be replaced again (its digest is that of what `put` wrote).
#[test]
fn x_delta_struct_kit_8_replace_writes_over_a_secret_that_is_still_what_was_read() {
    let store = Racing::new();
    store.store("trial/list", "phone-1");
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Found(_, there) = seen("trial/list", "the list").unwrap() else {
        panic!("it is stored");
    };
    replace(&there, "trial/list", "phone-1,phone-2").unwrap();
    assert_eq!(store.held("trial/list").as_deref(), Some("phone-1,phone-2"));
    // `put` made or wrote it: its proof names what `put` wrote, so a replacement of it holds
    let made = put("trial/list", "the list", "phone-9").unwrap();
    replace(&made, "trial/list", "phone-10").unwrap();
    assert_eq!(store.held("trial/list").as_deref(), Some("phone-10"));
    // the proof of a `create` is the same
    let Seen::Absent(none) = seen("trial/new", "the new one").unwrap() else {
        panic!("nothing is stored");
    };
    let made = create(none, "trial/new", "v1").unwrap();
    replace(&made, "trial/new", "v2").unwrap();
    assert_eq!(store.held("trial/new").as_deref(), Some("v2"));
}

/// A secret removed since the read is no secret to write over: refused, nothing written.
#[test]
fn x_delta_struct_kit_8_replace_refuses_a_secret_removed_since_it_was_read() {
    let store = Racing::new();
    store.store("trial/list", "phone-1");
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Found(_, there) = seen("trial/list", "the list").unwrap() else {
        panic!("it is stored");
    };
    store.unstore("trial/list");
    let writes = store.writes();
    let why = replace(&there, "trial/list", "phone-2").unwrap_err();
    assert!(why.contains("was removed from the key store"), "{why}");
    assert_eq!((store.held("trial/list"), store.writes()), (None, writes));
}

/// A secret that cannot be read again just before the write is not "unchanged": the failure has
/// its own words and nothing is written (a failed read is not an absent value).
#[test]
fn x_delta_struct_kit_8_replace_stops_when_the_second_look_cannot_read() {
    let store = Racing::new();
    store.store("trial/list", "phone-1");
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Found(_, there) = seen("trial/list", "the list").unwrap() else {
        panic!("it is stored");
    };
    store.lock_up_item(Some("trial/list"));
    let writes = store.writes();
    let why = replace(&there, "trial/list", "phone-2").unwrap_err();
    assert!(
        why.contains("could not be read again before it was written") && why.contains(LOCKED),
        "{why}"
    );
    store.lock_up_item(None);
    assert_eq!(store.held("trial/list").as_deref(), Some("phone-1"));
    assert_eq!(store.writes(), writes);
}

/// The creator's licence is for a secret that was not there when it was read: one that another run
/// made since is refused, nothing is written over it, and the words say a key store has no atomic
/// create (two runs that both read none and both look again at once stay a lease's matter).
#[test]
fn x_delta_struct_kit_8_create_refuses_a_secret_that_another_run_made_since_the_read() {
    let store = Racing::new();
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Absent(none) = seen("trial/map-key-ish", "the key").unwrap() else {
        panic!("nothing is stored");
    };
    store.store("trial/map-key-ish", "theirs");
    let writes = store.writes();
    let why = create(none, "trial/map-key-ish", "mine").unwrap_err();
    assert!(
        why.contains("was made by another run since") && why.contains("no atomic create"),
        "{why}"
    );
    assert_eq!(store.held("trial/map-key-ish").as_deref(), Some("theirs"));
    assert_eq!(store.writes(), writes, "nothing was written");
    // a second look that cannot read is a failure of its own, not an absent secret
    let Seen::Absent(none) = seen("trial/other", "the other").unwrap() else {
        panic!("nothing is stored");
    };
    store.lock_up_item(Some("trial/other"));
    let why = create(none, "trial/other", "mine").unwrap_err();
    assert!(
        why.contains("could not be read again before it was written"),
        "{why}"
    );
    assert_eq!(store.held("trial/other"), None);
}

/// `put` reads and writes in one call, and the write is the second look's: a change that lands
/// between its own read and its own write is refused too (a lost update inside `put`).
#[test]
fn x_delta_struct_kit_8_put_is_refused_by_a_change_between_its_own_read_and_its_write() {
    let store = Racing::new();
    store.store("trial/p", "mine-before");
    let (_run, _entered) = crate::ctx::begin(store.io());
    // another run writes right after put's read answered
    store.then_another_run_sets("trial/p", "trial/p", "theirs");
    let e = put("trial/p", "the p", "mine").unwrap_err();
    let said = format!("{e:#}");
    assert!(
        said.contains("did not take the p") && said.contains("changed in the key store since"),
        "{said}"
    );
    assert_eq!(store.held("trial/p").as_deref(), Some("theirs"));
    // and with nobody racing it is make-or-overwrite, as documented
    put("trial/p", "the p", "mine").unwrap();
    assert_eq!(store.held("trial/p").as_deref(), Some("mine"));
    put("trial/fresh", "the fresh one", "v").unwrap();
    assert_eq!(store.held("trial/fresh").as_deref(), Some("v"));
}

/// A creator that is refused after its read (another run made the secret) makes nothing: the
/// witness of a read-modify-write spends the same way, through `Seen::split` and `Witness::write`.
#[test]
fn x_delta_struct_kit_8_a_witness_writes_over_what_was_read_or_makes_what_was_not_and_not_otherwise(
) {
    let store = Racing::new();
    let (_run, _entered) = crate::ctx::begin(store.io());
    // none read: made
    let (value, witness) = seen("trial/w", "the w").unwrap().split();
    assert_eq!(value, None);
    witness.write("trial/w", "v1").unwrap();
    // one read: written over
    let (value, witness) = seen("trial/w", "the w").unwrap().split();
    assert_eq!(value.as_deref(), Some("v1"));
    witness.write("trial/w", "v2").unwrap();
    assert_eq!(store.held("trial/w").as_deref(), Some("v2"));
    // one read, changed since: refused, and the other run's value stands
    let (_, witness) = seen("trial/w", "the w").unwrap().split();
    store.store("trial/w", "theirs");
    let why = witness.write("trial/w", "v3").unwrap_err();
    assert!(why.contains("changed in the key store since"), "{why}");
    assert_eq!(store.held("trial/w").as_deref(), Some("theirs"));
    // a witness is for the name it was read under
    let (_, witness) = seen("trial/w", "the w").unwrap().split();
    let why = witness.write("trial/other", "v").unwrap_err();
    assert!(
        why.contains("read for trial/w, not for trial/other"),
        "{why}"
    );
}

/// The proofs carry a digest, and neither it nor the secret is ever printed.
#[test]
fn x_delta_struct_kit_8_a_found_prints_neither_the_secret_nor_its_digest() {
    let store = Racing::new();
    store.store("trial/s", "the-secret-value");
    let (_run, _entered) = crate::ctx::begin(store.io());
    let Seen::Found(_, there) = seen("trial/s", "the s").unwrap() else {
        panic!("it is stored");
    };
    let said = format!("{there:?}");
    assert!(said.contains("trial/s"), "{said}");
    assert!(!said.contains("the-secret-value"), "{said}");
    let digest = digest_of("the-secret-value");
    assert!(
        !said.contains(&format!("{digest:?}")) && !said.contains(&azlin_proto::hex(&digest)),
        "{said}"
    );
    let witness = Witness::Found(there);
    assert!(!format!("{witness:?}").contains("the-secret-value"));
}

/// A signing key read by its public half is compared by its public half: nobody is asked to unlock
/// the key to look again, a key replaced by another (another public half) is refused, and one that
/// is as it was is written over.
#[test]
fn x_delta_struct_kit_8_a_public_witness_looks_again_at_the_public_half_and_asks_nobody() {
    use azlin_proto::keys::Seed;
    let name = "trial/jwt-seed";
    let store = Racing::new();
    let (_run, _entered) = crate::ctx::begin(store.io());
    // the key is stored with its public half beside it, as the keyring keeps them
    let first = Seed::generate().to_b64();
    store.store(name, &first);
    store.store(
        &public_name(name),
        &public_half(name, &first).expect("a seed has a public half"),
    );
    let Seen::Found(public, there) = seen_public(name, "the JWT seed").unwrap() else {
        panic!("a key is kept");
    };
    assert_eq!(Some(public), public_half(name, &first));
    // as it was: written over, asking nobody
    let second = Seed::generate().to_b64();
    replace(&there, name, &second).unwrap();
    assert_eq!(store.held(name).as_deref(), Some(second.as_str()));
    assert_eq!(store.confirms(), 0, "nobody was asked to unlock the key");
    // another run replaces the key (and its half) after a read: refused, the other key stands
    let Seen::Found(_, there) = seen_public(name, "the JWT seed").unwrap() else {
        panic!("a key is kept");
    };
    let third = Seed::generate().to_b64();
    store.store(name, &third);
    store.store(
        &public_name(name),
        &public_half(name, &third).expect("a seed has a public half"),
    );
    let why = replace(&there, name, &Seed::generate().to_b64()).unwrap_err();
    assert!(why.contains("changed in the key store since"), "{why}");
    assert_eq!(store.held(name).as_deref(), Some(third.as_str()));
    assert_eq!(store.confirms(), 0, "nobody was asked to unlock the key");
}

/// `map key init` decides "none yet" from the `Absent` of its read and writes through `create`: a
/// map key that another azctl made right after that read is not written over (the code before this
/// called `put`, which read again and overwrote whatever was there), and the run that is refused
/// leaves the other key in place and publishes no row for a key it did not make.
#[test]
fn x_delta_struct_kit_8_map_key_init_does_not_write_over_a_key_another_azctl_made_since_its_read() {
    use super::super::config::secret_name;
    use super::super::faulty_db_tests::{fail_from, with_faulty_db_keys};
    let store = Racing::new();
    let keys = Arc::new(Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let held = store.clone();
    with_faulty_db_keys(
        dir.path(),
        "trial",
        &[],
        fail_from("a statement that is never sent", 0),
        Some(keys),
        move |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let name = secret_name("trial", "map-key");
            let theirs = fixture::map_key(0).entry();
            // the other azctl makes its map key right after this run's read answered "none"
            held.then_another_run_sets(&name, &name, &theirs);
            let e = super::super::map::key_init_with(
                &ctl,
                "trial",
                super::super::map::Root::Open(&fixture::root()),
            )
            .await
            .expect_err("a map key another azctl made since the read is not written over");
            assert!(
                format!("{e:#}").contains("was made by another run since"),
                "{e:#}"
            );
            assert_eq!(
                held.held(&name).as_deref(),
                Some(theirs.as_str()),
                "the other key stands"
            );
            let rows = ctl
                .client
                .query("select count(*) as n from map_keys", vec![])
                .await
                .unwrap();
            let published = rows.first().map(|r| r.i64("n")).unwrap();
            assert_eq!(
                published, 0,
                "no row was published for a key this run did not make"
            );
            // the run again keeps the key that is there, as `key_init` always did
            let (again, made) = super::super::map::key_init_with(
                &ctl,
                "trial",
                super::super::map::Root::Open(&fixture::root()),
            )
            .await
            .unwrap();
            assert!(!made);
            assert_eq!(again.entry(), theirs);
        },
    );
}
