//! The log of the test's space on one device.

use super::*;
use azlin_keys::OsEntropy;
use azlin_space_log::testkit::{Log, Person};
use azlin_space_log::{check, EntryName, NotTaken, Place, ShownHead, Space, Unknown};
use azlin_wire::ids::RepositoryName;

/// The device of `person`, as the orders name it.
fn known(person: &Person) -> KnownDevice {
    KnownDevice {
        member: person.author().member.to_string(),
        device: person.author().device.to_string(),
        public: BASE64.encode(person.key().public().to_bytes()),
    }
}

/// The first entry of the space 7, signed by this person, and its bytes. `author` is who the entry says that
/// made it.
fn first(person: &Person, author: Author, mark: u32) -> (EntryRef, Vec<u8>) {
    let log = Log::new(7);
    let any = log.change(person);
    let next = Next {
        number: any.number,
        before: any.before,
        restore_epoch: any.restore_epoch,
    };
    let body = body(log.space(), next, mark, author).unwrap();
    let written = body.sign(person.key(), &mut OsEntropy).unwrap();
    let name = EntryName::draw(&mut OsEntropy).unwrap();
    (written.at(name), written.bytes().to_vec())
}

/// What a reader makes of an entry when `writers` are the devices of the space.
fn read(entry: &EntryRef, bytes: &[u8], writers: &[KnownDevice]) -> Result<Remembered, NotTaken> {
    let members = Writers::read(writers).unwrap();
    let space = Space {
        id: Log::new(7).space(),
        place: Place::OneAfterTheOther,
        members: &members,
        restores: &[],
    };
    let head = ShownHead::from_folder(&entry.to_head_value()).unwrap();
    let taken = check(Read::Known(bytes), &space, &head)?;
    assert_eq!(*taken.entry().root(), root_of(5));
    Ok(taken.entry().remember())
}

/// A reader takes the entry of Anna, who is in the space. Bob signs well, and nobody there knows him, also when
/// his entry says that Anna's device made it.
#[test]
fn only_the_devices_of_the_space_can_write_in_its_log() {
    let (anna, bob) = (Person::new(1).unwrap(), Person::new(2).unwrap());
    let (hers, bytes) = first(&anna, anna.author(), 5);
    let note = read(&hers, &bytes, &[known(&anna)]).unwrap();
    assert_eq!(*note.entry(), hers);

    let as_anna = Author {
        signer: bob.author().signer,
        ..anna.author()
    };
    for author in [bob.author(), as_anna] {
        let (his, bytes) = first(&bob, author, 5);
        let taken = read(&his, &bytes, &[known(&anna)]);
        assert!(
            matches!(taken, Err(NotTaken::NotKnown(Unknown::Author { .. }))),
            "{taken:?}"
        );
    }
}

/// A process that was started again knows its newest state, also one that was never confirmed, and sends the
/// same entry again.
#[test]
fn what_a_device_wrote_down_is_there_after_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Newest::open(dir.path());
    assert_eq!(open().unwrap().ours(), Read::NotThere);
    let anna = Person::new(1).unwrap();
    let (before, bytes) = first(&anna, anna.author(), 5);
    let after = read(&before, &bytes, &[known(&anna)]).unwrap();
    let (made, bytes) = first(&anna, anna.author(), 6);
    let work = Work {
        mark: 6,
        after: Some(Noted(after.clone())),
        made: Named(made),
    };
    let one = open().unwrap();
    one.keep(work.made, &bytes).unwrap();
    one.is_now(Stands::Unsent(work.clone())).unwrap();

    let two = open().unwrap();
    let ours = Ours::Unsent {
        after: Some(after.clone()),
        root: root_of(6),
    };
    assert_eq!(two.ours(), Read::Known(ours));
    assert_eq!(two.made(work.made), Read::Known(bytes));
    assert_eq!(two.made(Named(before)), Read::NotThere);
    two.is_now(Stands::At(Noted(after.clone()))).unwrap();
    assert_eq!(open().unwrap().ours(), Read::Known(Ours::At(after)));

    std::fs::write(dir.path().join(NEWEST), "{\"at\":").unwrap();
    assert!(open().is_err(), "it must not begin from nothing");
}

#[test]
fn the_storage_takes_the_name_of_an_entry() {
    let anna = Person::new(1).unwrap();
    let (entry, _) = first(&anna, anna.author(), 5);
    RepositoryName::parse(&entry.object()).unwrap();
    assert!(entry.object().starts_with(&format!("{LOG}/")));
    assert_eq!(Named(entry).head().number, 1);
}
