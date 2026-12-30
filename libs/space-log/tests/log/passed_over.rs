//! A false entry names one before it, and nobody can judge that one. The author of the false one has left, and he must not stop the devices
//! that took it.

use azlin_known::{Read, Why};
use azlin_seams::{Hash48, RestoreEpoch, SpaceId, UnixTime};
use azlin_space_log::testkit::{at, Log, Person};
use azlin_space_log::walk::KEPT_IN_A_ROW;
use azlin_space_log::{
    part, Author, Before, Checked, Contradiction, EndOfList, Entries, EntryName, EntryRef, Fits,
    KeyChange, Members, NotTaken, Ours, Part, PassedOver, Position, Refusal, Remembered, Space,
    Unknown, WhichList, Writer,
};

use crate::forms::Parts;
use crate::way::checkpoint;
use crate::world::{number, World};

/// This computer has read entries 1 and 2 of Anna.
struct Start {
    first: EntryRef,
    second: EntryRef,
    note: Remembered,
}

impl Start {
    fn of(world: &mut World) -> Start {
        let first = world.anna_writes(1);
        let second = world.anna_writes(1);
        let note = world.noted(&second);
        Start {
            first,
            second,
            note,
        }
    }

    /// Bob makes a checkpoint on top of the newest entry. It lists entry 2 and then these, so the computer takes it without a look at them.
    fn takes_the_list_of_bob(&self, world: &mut World, listed: &[EntryRef]) -> Remembered {
        let own = core::iter::once(&self.second);
        let listed: Vec<Hash48> = own.chain(listed).map(EntryRef::hash).collect();
        let list = world.bob_writes_with(|body| {
            body.position = at(5, 0);
            body.kind = checkpoint(&self.first, listed);
        });
        let before = world.log.opened_so_far();
        let list = world.taken(&list);
        let note = world.walk(&self.note, &list, |walk| walk.remember());
        assert_eq!(world.log.opened_so_far() - before, 1, "only the list");
        note.unwrap()
    }
}

/// The storage gives this answer about one entry, and gives out all others.
struct Answers<'a> {
    log: &'a Log,
    entry: EntryRef,
    answer: Read<&'a [u8]>,
}

impl Entries for Answers<'_> {
    fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        if *entry == self.entry {
            self.answer.map(<[u8]>::to_vec)
        } else {
            self.log.opened(entry)
        }
    }
}

/// Bob names an entry as the one before his checkpoint, most often an entry 3. What comes when this computer asks for it?
struct Case {
    world: World,
    start: Start,
    third: EntryRef,
    ours: Remembered,
}

impl Case {
    /// `third` puts an entry 3 on top of entry 2. Then Bob is taken out, and the storage shows entry 2 again.
    fn new(third: impl FnOnce(&mut World) -> EntryRef) -> Case {
        let mut world = World::new();
        let start = Start::of(&mut world);
        let third = third(&mut world);
        let ours = start.takes_the_list_of_bob(&mut world, &[third]);
        world.bob_is_out_and_the_new_key_names(&start.second);
        Case {
            world,
            start,
            third,
            ours,
        }
    }

    fn part_with(&self, space: Space<'_>, entries: &dyn Entries) -> Result<Part, NotTaken> {
        part(space, &self.ours, &self.shown(), entries)
    }

    fn shown(&self) -> Checked {
        self.world.taken(&self.start.second)
    }

    fn part(&self) -> Result<Part, NotTaken> {
        let entries = &self.world.log;
        self.world.in_space(|space| self.part_with(space, entries))
    }

    fn part_when_the_storage_answers(&self, answer: Read<&[u8]>) -> Result<Part, NotTaken> {
        let entries = Answers {
            log: &self.world.log,
            entry: self.third,
            answer,
        };
        self.world.in_space(|space| self.part_with(space, &entries))
    }

    /// The computer goes on from its own entry 2, and Bob's checkpoint falls.
    #[track_caller]
    fn goes_on(&self, part: Result<Part, NotTaken>) -> Option<PassedOver> {
        let part = part.unwrap();
        assert_eq!(part.common.unwrap().entry(), &self.start.second);
        assert!(
            matches!(part.ours, Ours::Fell(_)),
            "it goes on, and not: {:?}",
            part.ours
        );
        part.passed_over
    }

    fn not_shown(&self, why: impl Into<NotTaken>) -> Option<PassedOver> {
        Some(PassedOver::NotShown {
            entry: self.third.point,
            why: why.into(),
        })
    }
}

fn by_bob(world: &mut World) -> EntryRef {
    world.bob_writes_with(|body| body.position = at(5, 0))
}

#[test]
fn an_entry_that_was_never_stored_stops_nobody() {
    let mut case = Case::new(by_bob);
    let third = case.third;
    case.world.log.lose(&third);
    let passed_over = case.goes_on(case.part());
    assert_eq!(passed_over, case.not_shown(Unknown::Missing));
}

/// Anna has written entry 3 on another computer, and Bob lists it as it is right. Then the server takes both away.
#[test]
fn a_good_entry_that_the_server_hides_is_named() {
    let mut case = Case::new(|world| world.anna_writes(1));
    // The computer hears of it when the server gives out the entry, and when it does not.
    let part = case.part().unwrap();
    assert!(matches!(part.ours, Ours::CountUpTo { last, .. } if last == case.third.point));
    assert_eq!(part.passed_over, None);
    let third = case.third;
    case.world.log.lose(&third);
    let passed_over = case.goes_on(case.part());
    assert_eq!(passed_over, case.not_shown(Unknown::Missing));
}

#[test]
fn rubbish_with_the_right_hash_is_no_entry_and_nothing_is_missing() {
    let unreadable = |world: &mut World| {
        let rubbish = b"rubbish".to_vec();
        world.log.add_bytes(number(3), rubbish).unwrap()
    };
    let of_another_space = |world: &mut World| {
        let mut body = world.log.change(&world.bob);
        body.space = SpaceId::from_bytes([99; 16]);
        world.log.add_as_it_is(&world.bob, &body).unwrap()
    };
    for third in [unreadable, of_another_space] {
        let case = Case::new(third);
        let passed_over = case.goes_on(case.part());
        assert_eq!(passed_over, Some(PassedOver::NoEntry(case.third.point)));
    }
}

/// The name of an object is no sum of its bytes, so Bob can have stored other bytes there than the ones that he names.
#[test]
fn an_entry_that_nobody_can_judge_stops_nobody_and_is_named() {
    let case = Case::new(by_bob);
    let answer = b"other bytes".as_slice();
    let passed_over = case.goes_on(case.part_when_the_storage_answers(Read::Known(answer)));
    assert!(matches!(
        passed_over,
        Some(PassedOver::NotShown {
            entry,
            why: NotTaken::Refused(Refusal::Contradiction(Contradiction::Hash { .. })),
        }) if entry == case.third.point
    ));
    // The seal does not open, or there is no end to it.
    for why in [Why::Unreadable, Why::TooLong { most: 9 }] {
        let part = case.part_when_the_storage_answers(Read::NotKnown(why));
        let not_read = case.not_shown(Unknown::NotRead(why));
        assert_eq!(case.goes_on(part), not_read);
    }
    // An entry that says that a newer program has made it. No update will ever read this one.
    let case = Case::new(|world| {
        let entry = by_bob(world);
        let newer = Parts::of(world.log.bytes(&entry).unwrap()).with_form(99);
        world.log.add_bytes(number(3), newer).unwrap()
    });
    let passed_over = case.goes_on(case.part());
    assert_eq!(passed_over, case.not_shown(Unknown::Newer { form: 99 }));
    // Its author is in no list.
    let stranger = Person::new(9).unwrap();
    let case = Case::new(|world| {
        let body = world.log.change(&stranger);
        world.log.add(&stranger, &body).unwrap()
    });
    let author = stranger.author();
    let nobody_knows = Unknown::Author {
        member: author.member,
        device: author.device,
    };
    assert_eq!(case.goes_on(case.part()), case.not_shown(nobody_knows));
    // It was looked up at a place that the lists do not have.
    let mut case = Case::new(|world| world.anna_writes_with(|body| body.position = at(1_000, 0)));
    case.world.people.read_only_to(at(20, 0));
    let not_there = Unknown::NotReadYet {
        entry: case.third.point,
        list: WhichList::Members,
        place: at(1_000, 0).space_chain,
    };
    assert_eq!(case.goes_on(case.part()), case.not_shown(not_there));
}

/// Anna has written entry 3, and Bob names it as a 4. The bytes have the hash that he names, and still it is no rubbish: `b.txt` is in it.
#[test]
fn a_good_entry_under_a_wrong_number_is_named() {
    let case = Case::new(|world| {
        let third = world.anna_writes(1);
        let bytes = world.log.bytes(&third).unwrap().to_vec();
        world.log.add_bytes(number(4), bytes).unwrap()
    });
    let another_number = Refusal::Contradiction(Contradiction::Number {
        head: number(4),
        entry: number(3),
    });
    let passed_over = case.goes_on(case.part());
    assert_eq!(passed_over, case.not_shown(another_number));
}

/// Anna has written entry 5 after a restore, and the server has not told this computer of that restore. Without its notice the entry only
/// seems to leave out numbers.
#[test]
fn an_entry_after_a_restore_without_a_notice_is_named() {
    let restore = RestoreEpoch::new(1);
    let case = Case::new(|world| {
        world.anna_writes_with(|body| {
            body.number = number(5);
            body.restore_epoch = restore;
        })
    });
    let no_notice = Refusal::NotAnnounced { epoch: restore };
    let passed_over = case.goes_on(case.part());
    assert_eq!(passed_over, case.not_shown(no_notice));
}

/// The device of the author waits until noon.
struct UntilNoon<'a> {
    author: Author,
    members: &'a dyn Members,
}

const NOON: UnixTime = UnixTime::from_secs(1_800_043_200);

impl Members for UntilNoon<'_> {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        if *author == self.author {
            Read::Known(Writer::NotYet { until: NOON })
        } else {
            self.members.writer(author, at)
        }
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        self.members.key_changes()
    }

    fn fits(&self, list: WhichList, place: &azlin_regbase::Place) -> Fits {
        self.members.fits(list, place)
    }

    fn end(&self, list: WhichList) -> Option<EndOfList> {
        self.members.end(list)
    }
}

/// The same question has another answer once the storage can be reached, the key has come, or the waiting time is over.
#[test]
fn what_can_be_judged_in_a_moment_is_waited_for() {
    let new_laptop = Person::new(8).unwrap();
    let case = Case::new(|world| {
        world.people.let_in(&new_laptop, 0);
        let body = world.log.change(&new_laptop);
        world.log.add(&new_laptop, &body).unwrap()
    });
    for why in [Why::NoAnswer, Why::Refused] {
        assert_eq!(
            case.part_when_the_storage_answers(Read::NotKnown(why)),
            Err(NotTaken::NotKnown(Unknown::NotRead(why)))
        );
    }
    let author = new_laptop.author();
    let part = case.world.in_space(|space| {
        let members = UntilNoon {
            author,
            members: space.members,
        };
        let space = Space {
            members: &members,
            ..space
        };
        case.part_with(space, &case.world.log)
    });
    let waiting = Unknown::Waiting {
        member: author.member,
        device: author.device,
        until: NOON,
    };
    assert_eq!(part, Err(NotTaken::NotKnown(waiting)));
}

/// Bob writes an entry in Anna's name and names it before his own. This computer has never taken it, so nobody has looked at the signature.
/// If it counted, the computer would say that Anna's work is gone, and would take nothing from the storage any more.
#[test]
fn an_entry_in_the_name_of_somebody_else_is_no_good_one() {
    let case = Case::new(|world| {
        let as_anna = world.log.change(&world.anna);
        world.log.add_as_it_is(&world.bob, &as_anna).unwrap()
    });
    assert_eq!(case.goes_on(case.part()), None);
}

/// Anna's entry 4 is a true one, and Bob names it. This computer has never seen it, and the 3 before it is not there any more.
#[test]
fn what_lies_before_an_entry_that_is_only_said_stops_nobody_either() {
    let mut before = None;
    let mut case = Case::new(|world| {
        before = Some(world.anna_writes(1));
        world.anna_writes(1)
    });
    let before = before.unwrap();
    case.world.log.lose(&before);
    let part = case.part().unwrap();
    assert_eq!(part.common.unwrap().entry(), &case.start.second);
    assert!(matches!(part.ours, Ours::CountUpTo { last, .. } if last == case.third.point));
    let not_shown = PassedOver::NotShown {
        entry: before.point,
        why: Unknown::Missing.into(),
    };
    assert_eq!(part.passed_over, Some(not_shown));
}

/// Everything else stops the search: what this computer has read itself, and what the storage's own history needs.
#[test]
fn an_entry_that_somebody_true_names_still_has_to_be_there() {
    let missing = Err(NotTaken::NotKnown(Unknown::Missing));
    let mut world = World::new();
    let start = Start::of(&mut world);
    let third = by_bob(&mut world);
    let ours = start.takes_the_list_of_bob(&mut world, &[third]);
    world.bob_is_out_and_the_new_key_names(&start.first);
    // The storage shows entry 1, and the computer does not find its own entry 2.
    let theirs = world.taken(&start.first);
    world.log.lose(&start.second);
    let answer = world.in_space(|space| part(space, &ours, &theirs, &world.log));
    assert_eq!(answer, missing);
    // The storage shows another 3, and does not have the entry before it.
    world.log.go_back_to(&start.first);
    let before = world.anna_writes(1);
    let shown = world.anna_writes(1);
    let theirs = world.taken(&shown);
    world.log.lose(&before);
    let answer = world.in_space(|space| part(space, &ours, &theirs, &world.log));
    assert_eq!(answer, missing);
}

/// Bob names Anna's true entry 3, and gives its object another name. Where the storage's history has this entry, its own name counts.
#[test]
fn a_false_name_for_a_true_entry_leads_nobody_astray() {
    for is_listed in [false, true] {
        let mut world = World::new();
        let start = Start::of(&mut world);
        let third = world.anna_writes(1);
        let list = world.bob_writes_with(|body| {
            body.before = Before::After(EntryRef {
                name: EntryName::from_bytes([9; EntryName::LEN]),
                ..third
            });
            body.position = at(5, 0);
            let listed = vec![start.second.hash(), third.hash()];
            body.kind = checkpoint(&start.first, listed);
        });
        let list = world.taken(&list);
        let ours = world.walk(&start.note, &list, |walk| walk.remember());
        let ours = ours.unwrap();
        world.log.go_back_to(&third);
        let shown = if is_listed {
            world.anna_writes_a_checkpoint(&start.first)
        } else {
            world.anna_writes(1)
        };
        world.bob_is_out_and_the_new_key_names(&shown);
        let theirs = world.taken(&shown);
        let part = world
            .in_space(|space| part(space, &ours, &theirs, &world.log))
            .unwrap();
        assert!(matches!(part.ours, Ours::Fell(_)), "{is_listed}");
        assert_eq!(part.passed_over, None, "{is_listed}");
        // Only the storage knows where the entry lies. In a list it stands without a name, and then an older one is found.
        let common = if is_listed { start.second } else { third };
        assert_eq!(part.common.unwrap().entry(), &common, "{is_listed}");
    }
}

/// Bob has written a long row of entries beside the log. This computer does not read on to its end.
#[test]
fn a_long_row_of_false_entries_ends_the_search_and_not_the_program() {
    let mut world = World::new();
    let start = Start::of(&mut world);
    let row: Vec<EntryRef> = (0..=KEPT_IN_A_ROW).map(|_| by_bob(&mut world)).collect();
    let ours = start.takes_the_list_of_bob(&mut world, &row);
    world.bob_is_out_and_the_new_key_names(&start.second);
    let theirs = world.taken(&start.second);
    let part = world
        .in_space(|space| part(space, &ours, &theirs, &world.log))
        .unwrap();
    assert_eq!(part.common.unwrap().entry(), &start.second);
    assert!(matches!(part.ours, Ours::Fell(_)));
    let too_far = PassedOver::NotShown {
        entry: row[0].point,
        why: Unknown::TooFar.into(),
    };
    assert_eq!(part.passed_over, Some(too_far));
}
