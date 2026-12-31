//! One entry and the head that points to it.

use azlin_known::{Read, Why};
use azlin_regbase::SetError;
use azlin_seams::{Epoch, Hash48, MemberId, RestoreEpoch, SpaceId, VerifyError};
use azlin_space_log::testkit::{at, Log, Person};
use azlin_space_log::{
    check, goes_on, Before, Body, Contradiction, EntryRef, GoesOn, Kind, Next, NotTaken, Place,
    Refusal, Replaced, Sealed, ShownHead, Taken, Unknown, UpTo, WhichList, MOST_LEFT_OUT,
};

use crate::forms::{with_signatures, Parts};
use crate::world::{
    number, refused, restored_to, restored_to_the_beginning, World, NOTHING, SPACE,
};

#[test]
fn an_entry_of_a_member_is_taken_with_what_it_says() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let second = world.bob_writes_with(|_| {});
    let taken = world.look(&second).unwrap();
    let entry = taken.entry();
    assert_eq!(entry.entry(), &second);
    assert_eq!(entry.body().author, world.bob.author());
    assert_eq!(entry.body().before, Before::After(first));
    let next = Next {
        number: number(3),
        before: Before::After(second),
        restore_epoch: RestoreEpoch::ZERO,
    };
    assert_eq!(taken.next(), Some(next));
}

#[test]
fn an_entry_of_somebody_who_is_no_member_is_refused() {
    let mut world = World::new();
    world.anna_writes(1);
    // Carl has the key of the space, from wherever, and signs with his own.
    let body = world.log.change(&world.carl);
    let by_carl = world.log.add(&world.carl, &body).unwrap();
    assert!(matches!(
        refused(world.look(&by_carl)),
        Refusal::NoRight { member, .. } if member == world.carl.author().member
    ));
    // He writes Anna's name into it.
    let body = world.log.change(&world.anna);
    let as_anna = world.log.add_as_it_is(&world.carl, &body).unwrap();
    assert_eq!(
        refused(world.look(&as_anna)),
        Refusal::BadSignature(VerifyError::BadSignature)
    );
}

#[test]
fn an_author_whom_nobody_knows_is_not_known() {
    let mut world = World::new();
    let stranger = Person::new(9).unwrap();
    let body = world.log.change(&stranger);
    let entry = world.log.add(&stranger, &body).unwrap();
    let author = stranger.author();
    let nobody = Unknown::Author {
        member: author.member,
        device: author.device,
    };
    assert_eq!(world.look(&entry), Err(NotTaken::NotKnown(nobody)));
}

#[test]
fn a_guest_with_the_id_of_a_member_is_somebody_else() {
    let mut world = World::new();
    let body = world.log.change(&world.anna);
    let same_number = Person::guest(1, 5, 0).unwrap();
    assert_eq!(same_number.author().member, MemberId::from_bytes([1; 16]));
    let mut body = body;
    body.author = same_number.author();
    let entry = world.log.add(&same_number, &body).unwrap();
    assert!(matches!(
        world.look(&entry),
        Err(NotTaken::NotKnown(Unknown::Author { .. }))
    ));
    world.people.let_in(&same_number, 0);
    assert!(world.look(&entry).is_ok());
}

#[test]
fn a_member_list_that_was_not_read_so_far_leaves_it_open() {
    let mut world = World::new();
    world.people.read_only_to(at(4, 4));
    let entry = world.anna_writes_with(|body| body.position = at(5, 4));
    let not_read_yet = Unknown::NotReadYet {
        entry: entry.point,
        list: WhichList::Members,
        place: at(5, 4).space_chain,
    };
    assert_eq!(world.look(&entry), Err(not_read_yet.into()));
}

#[test]
fn an_older_entry_under_a_new_number_is_refused() {
    let mut world = World::new();
    let old = world.anna_writes(1);
    world.anna_writes(3);
    assert_eq!(
        refused(world.look_at(&world.head(5, 0, &old))),
        Refusal::Contradiction(Contradiction::Number {
            head: number(5),
            entry: number(1),
        })
    );
}

#[test]
fn an_entry_of_another_space_is_refused() {
    let mut world = World::new();
    let mut other = Log::new(8);
    let body = other.change(&world.anna);
    let written = other.add(&world.anna, &body).unwrap();
    let bytes = other.bytes(&written).unwrap().to_vec();
    let entry = world.log.add_bytes(number(1), bytes).unwrap();
    assert_eq!(
        refused(world.look(&entry)),
        Refusal::OtherSpace {
            asked: SpaceId::from_bytes([SPACE; 16]),
            entry: SpaceId::from_bytes([8; 16]),
        }
    );
}

#[test]
fn each_field_that_differs_from_the_head_is_a_contradiction() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let entry = world.anna_writes(1);
    // The number beside the head, higher and lower.
    for shown in [1, 3] {
        assert_eq!(
            refused(world.look_at(&world.head(shown, 0, &entry))),
            Refusal::Contradiction(Contradiction::Number {
                head: number(shown),
                entry: number(2),
            })
        );
    }
    // The restore epoch beside it.
    assert_eq!(
        refused(world.look_at(&world.head(2, 1, &entry))),
        Refusal::Contradiction(Contradiction::RestoreEpoch {
            head: RestoreEpoch::new(1),
            entry: RestoreEpoch::ZERO,
        })
    );
    // The number, the hash and the one before in the value of the head. The storage gives the entry that the name says.
    let bytes = world.log.bytes(&entry).unwrap();
    let look = |claimed: EntryRef, shown: u64| {
        let head = world.head(shown, 0, &claimed);
        world.in_space(|space| check(Read::Known(bytes), &space, &head))
    };
    let mut other_number = entry;
    other_number.point.number = number(3);
    assert_eq!(
        refused(look(other_number, 3)),
        Refusal::Contradiction(Contradiction::Number {
            head: number(3),
            entry: number(2),
        })
    );
    let mut other_hash = entry;
    other_hash.point.hash = Hash48::from_bytes([3; 48]);
    assert_eq!(
        refused(look(other_hash, 2)),
        Refusal::Contradiction(Contradiction::Hash {
            head: Hash48::from_bytes([3; 48]),
            entry: entry.hash(),
        })
    );
    for other in [Replaced::Nothing, Replaced::Head(first.hash())] {
        let mut other_before = entry;
        other_before.replaced = other;
        assert_eq!(
            refused(look(other_before, 2)),
            Refusal::Contradiction(Contradiction::Replaced {
                head: other,
                entry: Replaced::Head(first.value_hash()),
            })
        );
    }
    assert!(look(entry, 2).is_ok());
}

/// What the storage asks before it takes a new head.
#[test]
fn an_entry_replaces_only_the_head_that_it_names() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let second = world.anna_writes(1);
    let [first_head, second_head] = [first, second].map(|entry| entry.value_hash());
    assert!(first.replaces(None));
    assert!(second.replaces(Some(&first_head)));
    assert!(!first.replaces(Some(&first_head)));
    assert!(!second.replaces(None));
    assert!(!second.replaces(Some(&second_head)));
}

/// The head can be made to fit the changed bytes, because nobody signs it. So it is the entry itself that has to notice.
#[test]
fn a_changed_byte_anywhere_is_refused() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let good = world.log.bytes(&entry).unwrap().to_vec();
    let text = Parts::of(&good).text.len();
    // Every byte of the text and of the frame around it, and every 29th of the 4,765 bytes of the signatures.
    let places = (0..text + 200).chain((text + 200..good.len()).step_by(29));
    let mut signatures_that_fail = 0;
    for place in places.chain([good.len() - 1]) {
        let mut bytes = good.clone();
        bytes[place] ^= 1;
        let changed = world.log.add_bytes(number(1), bytes).unwrap();
        match world.look(&changed) {
            Ok(taken) => panic!("byte {place} was changed and it was taken: {taken:?}"),
            Err(NotTaken::Refused(Refusal::BadSignature(_))) => signatures_that_fail += 1,
            Err(_) => {}
        }
    }
    // Most of the changes can be read, and only the signature tells.
    assert!(
        signatures_that_fail > 200,
        "only {signatures_that_fail} came as far as the signature"
    );
}

#[test]
fn a_longer_or_shorter_entry_is_not_read() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let good = world.log.bytes(&entry).unwrap().to_vec();
    let longer = [good.as_slice(), &[0]].concat();
    for bytes in [longer, good[..good.len() - 1].to_vec(), Vec::new()] {
        let entry = world.log.add_bytes(number(1), bytes).unwrap();
        assert_eq!(
            world.look(&entry),
            Err(NotTaken::NotKnown(Unknown::Unreadable))
        );
    }
}

#[test]
fn one_signature_of_two_is_refused() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let parts = Parts::of(world.log.bytes(&entry).unwrap());
    let set = &parts.signatures;
    // A set is 24 bytes of header, the number of signatures, and for each one 24 bytes and the signature. The first is Ed25519 with 64
    // bytes, the second ML-DSA-87.
    let (header, rest) = set.split_at(24);
    let (ed25519, ml_dsa) = rest[2..].split_at(24 + 64);
    assert_eq!(rest[..2], [0, 2]);
    let only = |one: &[u8]| [header, &[0, 1], one].concat();
    let without_ml_dsa = with_signatures(&parts, &only(ed25519));
    let entry = world.log.add_bytes(number(1), without_ml_dsa).unwrap();
    assert_eq!(
        refused(world.look(&entry)),
        Refusal::Signatures(SetError::Missing)
    );
    let without_ed25519 = with_signatures(&parts, &only(ml_dsa));
    let entry = world.log.add_bytes(number(1), without_ed25519).unwrap();
    assert!(matches!(
        refused(world.look(&entry)),
        Refusal::Signatures(_)
    ));
}

#[test]
fn an_unreadable_entry_is_not_known_and_not_the_same() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let head = world.head_of(&entry);
    let look = |opened| world.in_space(|space| check(opened, &space, &head));
    assert_eq!(look(NOTHING), Err(NotTaken::NotKnown(Unknown::Missing)));
    assert_eq!(
        look(Read::NotKnown(Why::Refused)),
        Err(NotTaken::NotKnown(Unknown::NotRead(Why::Refused)))
    );
    // An entry of a program that is newer than this one.
    let newer = Parts::of(world.log.bytes(&entry).unwrap()).with_form(3);
    let entry = world.log.add_bytes(number(1), newer).unwrap();
    assert_eq!(
        world.look(&entry),
        Err(NotTaken::NotKnown(Unknown::Newer { form: 3 }))
    );
    // A head that is none.
    let shown = ShownHead::from_server(number(1), RestoreEpoch::ZERO, b"main");
    assert_eq!(shown, Err(Unknown::HeadValue));
}

#[test]
fn a_restored_head_points_to_an_old_entry_and_needs_the_announcement() {
    let mut world = World::new();
    let old = world.anna_writes(2);
    world.anna_writes(2);
    // The storage goes back to entry 2 and gives it the number after the highest one.
    let head = world.head(5, 1, &old);
    assert_eq!(
        refused(world.look_at(&head)),
        Refusal::NotAnnounced {
            epoch: RestoreEpoch::new(1)
        }
    );
    // An announcement for another space is none.
    world.restores.push(restored_to(SPACE + 1, 1, &old));
    assert!(matches!(
        refused(world.look_at(&head)),
        Refusal::NotAnnounced { .. }
    ));
    world.restores.push(restored_to(SPACE, 1, &old));
    let taken = world.look_at(&head).unwrap();
    assert!(matches!(
        &taken,
        Taken::Restored { entry, number, epoch }
            if entry.entry() == &old && *number == self::number(5) && epoch.get() == 1
    ));
    // The next entry has number 6, follows entry 2 and says that there was a restore.
    let next = taken.next().unwrap();
    assert_eq!((next.number, next.before), (number(6), Before::After(old)));
    let entry = world.anna_writes_with(|body| {
        body.number = next.number;
        body.before = next.before;
        body.restore_epoch = next.restore_epoch;
    });
    let head = world.head(6, 1, &entry);
    assert!(matches!(world.look_at(&head), Ok(Taken::Newest(_))));
}

/// The operator has set the storage back to entry 3 and signed that. The server could now show entry 2, in which a file is missing, and say
/// that this is what the copy had. The same goes for entry 4, which is not in the copy.
#[test]
fn after_a_true_restore_only_the_entry_that_it_names_is_taken() {
    let mut world = World::new();
    let entries: Vec<EntryRef> = (0..4).map(|_| world.anna_writes(1)).collect();
    world.restores.push(restored_to(SPACE, 1, &entries[2]));
    let head = |entry: &EntryRef| world.head(5, 1, entry);
    assert!(matches!(
        world.look_at(&head(&entries[2])),
        Ok(Taken::Restored { .. })
    ));
    for other in [&entries[1], &entries[3]] {
        assert_eq!(
            refused(world.look_at(&head(other))),
            Refusal::NotTheRestored {
                epoch: RestoreEpoch::new(1),
                set_back_to: UpTo::Entry(entries[2].point),
                shown: other.number(),
            }
        );
    }
    // Another entry with the number that the restore names.
    let mut world = World::new();
    let first = world.anna_writes(1);
    let named = world.anna_writes(1);
    world.log.go_back_to(&first);
    let beside = world.bob_writes_with(|_| {});
    world.restores.push(restored_to(SPACE, 1, &named));
    assert!(matches!(
        refused(world.look_at(&world.head(3, 1, &beside))),
        Refusal::NotTheRestored { .. }
    ));
    // The copy was made before the first entry.
    world.restores = vec![restored_to_the_beginning(SPACE, 1)];
    assert!(matches!(
        refused(world.look_at(&world.head(3, 1, &first))),
        Refusal::NotTheRestored {
            set_back_to: UpTo::Nothing,
            ..
        }
    ));
    // A restore counts for a space only with the row of its log. Then the higher number is nothing but the word of the server.
    world.restores = vec![restored_to(SPACE + 1, 1, &named)];
    assert!(matches!(
        refused(world.look_at(&world.head(3, 1, &named))),
        Refusal::NotAnnounced { .. }
    ));
}

#[test]
fn a_space_made_after_a_restore_is_not_refused() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let second = world.anna_writes(1);
    // The storage was set back twice. The rows of both restores are about other spaces, because this one was not there yet.
    world.restores = vec![
        restored_to(SPACE + 1, 1, &first),
        restored_to(SPACE + 1, 2, &second),
    ];
    let next = world.look(&second).unwrap().next().unwrap();
    assert_eq!(next.restore_epoch, RestoreEpoch::ZERO);
    // How often the whole storage was set back is another number, and a head of this space that carries it is refused.
    assert_eq!(
        refused(world.look_at(&world.head(3, 2, &second))),
        Refusal::NotAnnounced {
            epoch: RestoreEpoch::new(2)
        }
    );
}

#[test]
fn a_state_from_before_an_announced_restore_is_refused() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    world.restores.push(restored_to(SPACE, 2, &entry));
    assert_eq!(
        refused(world.look(&entry)),
        Refusal::BeforeTheRestore {
            head: RestoreEpoch::ZERO,
            announced: RestoreEpoch::new(2),
        }
    );
}

#[test]
fn a_gap_in_the_numbers_needs_the_announcement() {
    let mut world = World::new();
    world.anna_writes(1);
    let gap = world.anna_writes_with(|body| body.number = number(7));
    assert_eq!(
        refused(world.look(&gap)),
        Refusal::Numbers {
            before: 1,
            number: number(7),
        }
    );
    // The author says that there was a restore, and nobody else does.
    let mut world = World::new();
    let first = world.anna_writes(1);
    let gap = world.anna_writes_with(|body| {
        body.number = number(7);
        body.restore_epoch = RestoreEpoch::new(1);
    });
    let head = world.head(7, 1, &gap);
    assert_eq!(
        refused(world.look_at(&head)),
        Refusal::NotAnnounced {
            epoch: RestoreEpoch::new(1)
        }
    );
    world.restores.push(restored_to(SPACE, 1, &first));
    assert!(matches!(world.look_at(&head), Ok(Taken::Newest(_))));
}

/// The storage was set back to entry 3. A member and a hacked server show an entry "after the restore" that stands on entry 1, or on
/// nothing. A device that was away since entry 1 would take it, and entries 2 and 3 would be gone without a word.
#[test]
fn the_first_entry_after_a_restore_stands_on_the_one_that_it_names() {
    let after = |world: &mut World, at: u64| {
        world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(1);
        })
    };
    let mut world = World::new();
    let first = world.anna_writes(1);
    let away = world.taken(&first).remember();
    let third = world.anna_writes(2);
    world.restores.push(restored_to(SPACE, 1, &third));
    let honest = after(&mut world, 5);
    let head = world.head(5, 1, &honest);
    assert!(matches!(world.look_at(&head), Ok(Taken::Newest(_))));

    let not_there = |number: u64| Refusal::NotOnTheRestored {
        number: self::number(number),
        epoch: RestoreEpoch::new(1),
        set_back_to: UpTo::Entry(third.point),
    };
    world.log.go_back_to(&first);
    let on_the_first = after(&mut world, 5);
    let head = world.head(5, 1, &on_the_first);
    assert_eq!(refused(world.look_at(&head)), not_there(5));
    // The same when it is not the newest one: whoever goes back to entry 1 finds it on the way.
    let on_top = after(&mut world, 6);
    let head = world.head(6, 1, &on_top);
    let newest = world.look_at(&head).unwrap().entry().clone();
    assert_eq!(
        world.in_space(|space| goes_on(space, &away, &newest, &world.log)),
        GoesOn::Refused(not_there(5))
    );
    // A whole new log.
    let mut another = World::new();
    another.restores.push(restored_to(SPACE, 1, &third));
    let begins = after(&mut another, 1);
    let head = another.head(1, 1, &begins);
    assert_eq!(refused(another.look_at(&head)), not_there(1));
    // That is right only when the copy had no entry yet.
    another.restores = vec![restored_to_the_beginning(SPACE, 1)];
    assert!(matches!(another.look_at(&head), Ok(Taken::Newest(_))));
}

/// Bob writes a checkpoint after a restore. It has entry 6 in its list and names entry 5 as the one before it, and its number is nearly the
/// highest one there is. Taken, it would be the last entry but one that the space ever gets.
#[test]
fn a_checkpoint_that_names_an_older_entry_cannot_use_up_the_numbers() {
    let mut world = World::new();
    world.restores.push(restored_to_the_beginning(SPACE, 1));
    let write = |world: &mut World, at: u64, change: &dyn Fn(&mut Body)| {
        let entry = world.bob_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(1);
            change(body);
        });
        let head = world.head(at, 1, &entry);
        (entry, world.look_at(&head))
    };
    let (fifth, _) = write(&mut world, 5, &|_| {});
    let (sixth, _) = write(&mut world, 6, &|_| {});
    let sums_up = |body: &mut Body| {
        body.before = Before::After(fifth);
        body.kind = Kind::Checkpoint {
            start: fifth,
            listed: vec![sixth.hash()],
            origins: Sealed::of(b"which entry brought which version"),
        };
    };
    let nearly_the_last = u64::MAX - 1;
    let too_many = Refusal::TooManyLeftOut {
        before: 5,
        number: number(nearly_the_last),
    };
    let (_, answer) = write(&mut world, nearly_the_last, &sums_up);
    assert_eq!(refused(answer), too_many);
    // With a shorter gap neither: it is not the first entry after the restore.
    let (_, answer) = write(&mut world, 8, &sums_up);
    assert!(matches!(refused(answer), Refusal::NotOnTheRestored { .. }));
    // The first one leaves out as many numbers as a restore may, and not one more.
    for (at, taken) in [(1 + MOST_LEFT_OUT, true), (2 + MOST_LEFT_OUT, false)] {
        let mut world = World::new();
        world.restores.push(restored_to_the_beginning(SPACE, 1));
        let (_, answer) = write(&mut world, at, &|_| {});
        assert_eq!(answer.is_ok(), taken, "{at}");
    }
}

/// Nobody signs the number of a head that was set back. A server puts it near the highest one, so that the next entry of an honest person
/// would be the last one but one.
#[test]
fn a_set_back_head_near_the_highest_number_is_refused() {
    let mut world = World::new();
    let copy = world.anna_writes(3);
    world.restores.push(restored_to(SPACE, 1, &copy));
    let nearly_the_last = u64::MAX - 2;
    let head = world.head(nearly_the_last, 1, &copy);
    assert_eq!(
        refused(world.look_at(&head)),
        Refusal::TooManyLeftOut {
            before: 3,
            number: number(nearly_the_last),
        }
    );
    // On the highest head that is taken somebody can still write.
    let head = world.head(3 + MOST_LEFT_OUT, 1, &copy);
    let next = world.look_at(&head).unwrap().next().unwrap();
    let entry = world.anna_writes_with(|body| {
        body.number = next.number;
        body.before = next.before;
        body.restore_epoch = next.restore_epoch;
    });
    let head = world.head(next.number.get(), 1, &entry);
    assert!(matches!(world.look_at(&head), Ok(Taken::Newest(_))));
}

#[test]
fn two_entries_are_brought_together_only_where_two_can_stand_side_by_side() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let by_anna = world.anna_writes(1);
    world.log.go_back_to(&first);
    let by_bob = world.bob_writes_with(|_| {});
    let both = Next::after_both(&world.taken(&by_anna), &world.taken(&by_bob)).unwrap();
    let merged = world.anna_writes_with(|body| {
        body.number = both.number;
        body.before = both.before;
    });
    assert_eq!(refused(world.look(&merged)), Refusal::MergedHere);
    world.place = Place::AtTheSameTime;
    assert!(world.look(&merged).is_ok());
}

/// The space has its second key since place 8 of the member list. Whoever names place 7 had not read of it, and nobody has read of a third.
#[test]
fn a_key_that_the_space_did_not_have_yet_is_refused() {
    let epoch = |number| Epoch::new(number).unwrap();
    let mut world = World::new();
    let named = world.anna_writes(1);
    let with_key = |world: &mut World, place, used| {
        world.log.go_back_to(&named);
        let entry = world.anna_writes_with(|body| {
            body.position = at(place, 0);
            body.key_epoch = epoch(used);
        });
        world.look(&entry)
    };
    let not_there_yet = |used, newest| Refusal::KeyNotThereYet {
        used: epoch(used),
        newest: epoch(newest),
    };
    for used in [2, u32::MAX] {
        let answer = with_key(&mut world, 0, used);
        assert_eq!(refused(answer), not_there_yet(used, 1));
    }
    world.bob_is_out_and_the_new_key_names(&named);
    for (place, used, newest) in [(7, 2, 1), (8, 3, 2)] {
        let answer = with_key(&mut world, place, used);
        assert_eq!(refused(answer), not_there_yet(used, newest));
    }
    assert!(with_key(&mut world, 8, 2).is_ok());
}

#[test]
fn an_entry_that_had_read_of_the_new_key_and_uses_the_old_one_is_refused() {
    let mut world = World::new();
    let named = world.anna_writes(1);
    world.bob_is_out_and_the_new_key_names(&named);
    let entry = world.anna_writes_with(|body| body.position = at(8, 0));
    assert_eq!(
        refused(world.look(&entry)),
        Refusal::OldKey {
            used: Epoch::FIRST,
            needed: Epoch::new(2).unwrap(),
        }
    );
    world.log.go_back_to(&named);
    let entry = world.anna_writes_with(|body| {
        body.position = at(8, 0);
        body.key_epoch = Epoch::new(2).unwrap();
    });
    assert!(world.look(&entry).is_ok());
}
