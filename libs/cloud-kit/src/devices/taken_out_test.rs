//! A computer that somebody else has taken out. No server is asked: the checked order stands in the test.

use azlin_client::enroll::OwnDevice;
use azlin_keys::strong::{KeyBundle, StrongKeys};
use azlin_regbase::Place as Entered;
use azlin_seams::{ChainSeq, Hash48, OsEntropy, RestoreEpoch};
use azul_storage::footprint::Allow;

use super::*;
use crate::{
    devices::{
        closed_file::{Named, Next, Sealed},
        sweep::tests::Bed,
    },
    state::StateDir,
};

const ANNA: MemberId = MemberId::from_bytes([7; 16]);
const NOW: i64 = 1_800_000_000;
const AN_HOUR: i64 = 3_600;

fn address() -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = "03".repeat(16);
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

/// An order of Anna. `number` is its place in the log. Its time is one that nobody goes by.
fn order(number: u64, what: What) -> Out {
    Out {
        entry: Entered {
            seq: ChainSeq::new(number),
            hash: Hash48::from_bytes([5; 48]),
            restores: RestoreEpoch::ZERO,
        },
        by: OrderedBy::Member(ANNA),
        at: Stamp::from_secs(1),
        what,
    }
}

const fn device(disk: Disk) -> What {
    What::Device { disk }
}

/// Anna's laptop with a synced folder: the storage has `sent.txt`, and `draft.txt` was never sent.
struct Laptop {
    bed: Bed,
    folder: AccountFolder,
    account: Account,
    own: OwnDevice,
    anna: KeyBundle,
}

impl Laptop {
    fn new(test: &str) -> Laptop {
        let bed = Bed::new(test);
        bed.file("letters/sent.txt", "sent");
        bed.syncs(&["letters/sent.txt"]);
        bed.file("letters/draft.txt", "only here");
        let state = StateDir::open(&bed.all.join("state")).unwrap();
        let folder = AccountFolder::of(&state.allowing_plain_secrets(Allow::PlainSecrets));
        let own = OwnDevice::draw(&mut OsEntropy).unwrap();
        folder.is_in(address(), (&own, ANNA), Vec::new()).unwrap();
        let anna = KeyBundle::generate(&mut OsEntropy).unwrap();
        folder.keeps_person_key(&anna).unwrap();
        Laptop {
            bed,
            folder,
            account: Account {
                address: address(),
                member: ANNA,
                spaces: Vec::new(),
            },
            own,
            anna,
        }
    }

    fn hears(&self, out: &Out, now: i64) -> TakenOutNow {
        let folders = [FolderHere {
            root: self.bed.root.clone(),
            state: Some(self.bed.state.clone()),
        }];
        obeys(
            &self.folder,
            (&self.account, self.own.id()),
            out,
            &folders,
            now,
        )
        .unwrap()
    }

    fn has_its_keys(&self) -> bool {
        matches!(here(&self.folder).unwrap(), Here::In(_))
            && self.folder.own_device(&address()).is_ok()
    }

    fn dir(&self) -> PathBuf {
        self.folder.erased().join(self.own.id().to_string())
    }

    /// The power went off before this step was done.
    fn stands_before(&self, step: Step) {
        let mut note: Note = read_json(&self.dir().join(NOTE)).unwrap().unwrap();
        note.step = step;
        note.write(&self.dir()).unwrap();
    }

    /// What Anna finds in the closed file.
    fn sealed(&self) -> Vec<(Named, String)> {
        let of = Of {
            account: address().account,
            device: self.own.id(),
        };
        let keys = vec![StrongKeys::from_bundle(&self.anna).unwrap()];
        let mut sealed = Sealed::open(&self.dir().join(CLOSED), of, keys).unwrap();
        let mut found = Vec::new();
        loop {
            match sealed.next().unwrap() {
                Next::File(name) => {
                    let text = std::io::read_to_string(sealed.body().unwrap()).unwrap();
                    found.push((name, text));
                }
                Next::Months(_) | Next::NotOpened => panic!("only files"),
                Next::End => return found,
            }
        }
    }
}

/// The draft of the laptop, as it lies in the closed file.
fn the_draft() -> Vec<(Named, String)> {
    let name = Named {
        place: "Drive".to_string(),
        key: "letters/draft.txt".to_string(),
    };
    vec![(name, "only here".to_string())]
}

const ONE_ONLY_HERE: Files = Files {
    only_here: 1,
    left: 0,
};

/// RED when the laptop keeps a key or a file that somebody could read, and when Anna loses the draft that no other computer has.
#[test]
fn a_lost_laptop_keeps_what_was_never_stored() {
    let laptop = Laptop::new("lost");
    let (by, ordered) = (OrderedBy::Member(ANNA), Stamp::from_secs(1));
    let shows = TakenOutNow::Shows {
        by,
        ordered,
        files: ONE_ONLY_HERE,
    };
    assert_eq!(laptop.hears(&order(40, device(Disk::Erase)), NOW), shows);
    assert_eq!(here(&laptop.folder).unwrap(), Here::Nobody);
    assert!(laptop.folder.own_device(&address()).is_err());
    assert!(!laptop.bed.there("letters/draft.txt"));
    assert!(
        laptop.bed.there("letters/sent.txt"),
        "nobody has read yet who ordered it"
    );
    let still = erasing_at(&laptop.folder, NOW + 30).unwrap();
    assert_eq!(still, Some(shows));

    let erased = TakenOutNow::Erased {
        by,
        ordered,
        files: ONE_ONLY_HERE,
    };
    let done = erasing_at(&laptop.folder, NOW + A_MINUTE).unwrap();
    assert_eq!(done, Some(erased));
    let left = std::fs::read_dir(&laptop.bed.root).unwrap();
    assert_eq!(left.count(), 0);
    // It is said once, and the closed file stays.
    assert_eq!(erasing_at(&laptop.folder, NOW + A_DAY).unwrap(), None);
    let closed = closed_files(&laptop.folder).unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!((closed[0].member, closed[0].files), (ANNA, ONE_ONLY_HERE));
    assert_eq!(laptop.sealed(), the_draft());
    laptop.bed.ends();
}

/// The battery is empty between any two steps, or in the middle of one. RED when the laptop does not go on, and when the draft is lost or a file stays.
#[test]
fn it_goes_on_where_the_power_went_off() {
    let steps = [
        Step::KeysGo,
        Step::Seals,
        Step::Shows { since: NOW },
        Step::Deletes,
        Step::Done,
    ];
    for (n, step) in steps.into_iter().enumerate() {
        let laptop = Laptop::new(&format!("power-{n}"));
        laptop.hears(&order(40, device(Disk::Erase)), NOW);
        // Everything up to here was done already, and nobody has written that down.
        laptop.stands_before(step);
        let mut last = None;
        for later in [A_MINUTE, 3 * A_MINUTE] {
            last = erasing_at(&laptop.folder, NOW + later).unwrap().or(last);
        }
        assert!(
            matches!(last, Some(TakenOutNow::Erased { .. })),
            "{step:?}: {last:?}"
        );
        assert_eq!(laptop.sealed(), the_draft(), "{step:?}");
        // In the last one the files would have been gone before.
        let has_gone = step != Step::Done;
        assert_eq!(!laptop.bed.there("letters/sent.txt"), has_gone, "{step:?}");
        laptop.bed.ends();
    }
}

/// The power went off after the keys had gone, and then Anna has let the laptop in again. RED when it deletes the new keys.
#[test]
fn the_keys_of_the_next_device_stay() {
    let laptop = Laptop::new("next");
    laptop.hears(&order(40, device(Disk::Erase)), NOW);
    laptop.stands_before(Step::KeysGo);
    let next = OwnDevice::draw(&mut OsEntropy).unwrap();
    let whose = (&next, ANNA);
    laptop.folder.is_in(address(), whose, Vec::new()).unwrap();
    erasing_at(&laptop.folder, NOW + 1).unwrap();
    let kept = laptop.folder.own_device(&address()).unwrap();
    assert_eq!(kept.id(), next.id());
    laptop.bed.ends();
}

/// Anna is locked out while somebody looks at what has happened, and tomorrow she is let in again. RED when anything of hers is gone then. The same
/// holds for every order that does not say "erase it".
#[test]
fn whoever_can_come_back_loses_nothing() {
    let laptop = Laptop::new("suspended");
    for what in [
        What::Suspended,
        What::Member,
        What::Account,
        device(Disk::Keep),
    ] {
        let out = order(40, what);
        assert_eq!(laptop.hears(&out, NOW), TakenOutNow::Closed(out));
        assert_eq!(erasing_at(&laptop.folder, NOW + A_DAY).unwrap(), None);
        assert!(laptop.has_its_keys(), "{what:?}");
        assert!(laptop.bed.there("letters/draft.txt"), "{what:?}");
        assert!(laptop.bed.there("letters/sent.txt"), "{what:?}");
    }
    laptop.bed.ends();
}

/// Nobody has said yes to the order with a finger, so somebody can still stop it. RED when the laptop goes by the time in the order, which a hacked
/// server can choose, and when it begins without a new proof.
#[test]
fn an_order_without_a_finger_waits_a_day_of_the_own_clock() {
    let laptop = Laptop::new("day");
    let in_a_day = |number| order(number, device(Disk::EraseInADay));
    let waits = |hours: i64| TakenOutNow::ErasesAfter {
        by: OrderedBy::Member(ANNA),
        ordered: Stamp::from_secs(1),
        seconds: (hours * AN_HOUR).unsigned_abs(),
    };
    assert_eq!(laptop.hears(&in_a_day(40), NOW), waits(24));
    assert_eq!(laptop.hears(&in_a_day(40), NOW + 10 * AN_HOUR), waits(14));
    // Without a server that shows the order again nothing begins, however late it is.
    let later = NOW + 40 * AN_HOUR;
    assert_eq!(erasing_at(&laptop.folder, later).unwrap(), None);
    assert!(laptop.has_its_keys());

    // Anna has found the laptop under the sofa and stops it.
    let stopped = order(40, device(Disk::Keep));
    assert_eq!(laptop.hears(&stopped, later), TakenOutNow::Closed(stopped));
    // Another order begins another day, also when nobody has stopped the one before.
    assert_eq!(laptop.hears(&in_a_day(41), later), waits(24));
    let later = later + 23 * AN_HOUR;
    assert_eq!(laptop.hears(&in_a_day(42), later), waits(24));
    assert!(laptop.has_its_keys() && laptop.bed.there("letters/draft.txt"));

    // The clock is set back. That hour does not count, and the day goes on.
    let back = later - 5 * AN_HOUR;
    assert_eq!(laptop.hears(&in_a_day(42), back), waits(24));
    let begun = laptop.hears(&in_a_day(42), back + 24 * AN_HOUR);
    assert!(matches!(begun, TakenOutNow::Shows { .. }), "{begun:?}");
    assert!(!laptop.has_its_keys());
    laptop.bed.ends();
}

/// Two folders with the same name have a name each in the closed file.
#[test]
fn every_folder_has_a_name() {
    let folder = |root: &str| FolderHere {
        root: PathBuf::from(root),
        state: None,
    };
    let folders = ["/a/Drive", "/b/drive", "/c/Photos", "/"].map(folder);
    let names: Vec<String> = places(&folders).into_iter().map(|one| one.name).collect();
    assert_eq!(names, ["Drive", "drive (2)", "Photos", "Files"]);
}
