use azlin_registry::AccountState;
use azlin_seams::{hash48, Hash48};

use super::support::{account, day, Draw, A, B, C};
use crate::moves::{
    next_step, MapSays, MoveBook, MoveError, MoveOrder, NewSide, NotCancelled, NotStarted, OldSide,
    Seen, Step, Wish, MAX_OPEN_MOVES,
};

const MOVING: MapSays = MapSays::Moving { from: A, to: B };

fn order(wish: Wish) -> MoveOrder {
    MoveOrder {
        account: account(1),
        from: A,
        to: B,
        wish,
    }
}

fn rows(state: u64) -> Hash48 {
    hash48("test", &[&state.to_be_bytes()])
}

/// The map and two groups with one account. Its rows are a number that every write raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct World {
    map: MapSays,
    old: Side,
    new: Side,
    today: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Nothing,
    Half,
    Held(u64),
    Open { rows: u64, since: u64 },
}

impl World {
    fn new() -> World {
        World {
            map: MapSays::In(A),
            old: Side::Open { rows: 1, since: 0 },
            new: Side::Nothing,
            today: 0,
        }
    }

    fn seen(&self) -> Seen {
        Seen {
            map: self.map,
            old: match self.old {
                Side::Nothing | Side::Half => OldSide::Gone,
                Side::Held(n) => OldSide::Held(rows(n)),
                Side::Open { .. } => OldSide::Open,
            },
            new: match self.new {
                Side::Nothing => NewSide::Nothing,
                Side::Half => NewSide::Part,
                Side::Held(n) => NewSide::Copy(rows(n)),
                Side::Open { since, .. } => NewSide::Open(day(since)),
            },
            today: day(self.today),
        }
    }

    /// Somebody saves a file. It lands in the group that the map names, when that one takes writes.
    fn write(&mut self) {
        let side = match self.map {
            MapSays::In(group) if group == B => &mut self.new,
            MapSays::In(_) | MapSays::Moving { .. } => &mut self.old,
        };
        if let Side::Open { rows, .. } = side {
            *rows += 1;
        }
    }

    /// The rows that the account has for the people in it.
    fn rows(&self) -> u64 {
        let side = match self.map {
            MapSays::In(group) if group == B => self.new,
            MapSays::In(_) | MapSays::Moving { .. } => self.old,
        };
        match side {
            Side::Held(rows) | Side::Open { rows, .. } => rows,
            Side::Nothing | Side::Half => panic!("nobody has the account: {self:?}"),
        }
    }

    fn does(&mut self, step: Step) {
        match step {
            Step::SignMoving => self.map = MOVING,
            Step::Hold => match self.old {
                Side::Open { rows, .. } => self.old = Side::Held(rows),
                Side::Held(_) => {}
                Side::Nothing | Side::Half => panic!("held nothing"),
            },
            Step::Copy => match self.old {
                Side::Held(rows) => self.new = Side::Held(rows),
                other => panic!("copied {other:?}"),
            },
            Step::DiscardCopy => self.new = Side::Nothing,
            Step::SignArrived => self.map = MapSays::In(B),
            Step::OpenNew => match self.new {
                Side::Held(rows) => {
                    self.new = Side::Open {
                        rows,
                        since: self.today,
                    }
                }
                other => panic!("opened {other:?}"),
            },
            Step::WaitUntil(_) => self.today += 1,
            Step::DeleteOld => self.old = Side::Nothing,
            Step::SignStaying => self.map = MapSays::In(A),
            Step::Release => match self.old {
                Side::Held(rows) => self.old = Side::Open { rows, since: 0 },
                other => panic!("released {other:?}"),
            },
            Step::Done | Step::Cancelled => {}
        }
    }
}

/// The whole way, step by step.
#[test]
fn a_move_goes_its_way_step_by_step() {
    let mut world = World::new();
    let mut steps = Vec::new();
    loop {
        world.write();
        let step = next_step(&order(Wish::Move), &world.seen()).unwrap();
        assert_eq!(
            next_step(&order(Wish::Move), &world.seen()),
            Ok(step),
            "asked twice"
        );
        if steps.last() != Some(&step) {
            steps.push(step);
        }
        if step == Step::Done {
            break;
        }
        world.does(step);
    }
    assert_eq!(
        steps,
        vec![
            Step::SignMoving,
            Step::Hold,
            Step::Copy,
            Step::SignArrived,
            Step::OpenNew,
            Step::WaitUntil(day(7)),
            Step::DeleteOld,
            Step::Done,
        ]
    );
    assert_eq!(world.today, 7, "the old copy stayed for a week");
    assert_eq!(world.map, MapSays::In(B));
}

/// AzCtl stops at any point, an import breaks off, and people go on writing. Whatever happens, no write that was taken is
/// ever gone, and the move ends.
#[test]
fn whatever_happens_no_write_is_lost_and_the_move_ends() {
    for seed in 0..500 {
        let mut draw = Draw::new(seed);
        let mut world = World::new();
        let mut order = order(Wish::Move);
        let mut most = 0;
        let mut finished = None;
        for _ in 0..400 {
            for _ in 0..draw.below(3) {
                world.write();
            }
            let has = world.rows();
            assert!(has >= most, "seed {seed}: a write is gone: {world:?}");
            most = has;
            let early = !matches!(world.map, MapSays::In(group) if group == B);
            if early && draw.below(40) == 0 {
                order.wish = Wish::Cancel;
            }
            let step = next_step(&order, &world.seen())
                .unwrap_or_else(|why| panic!("seed {seed}: {why}: {world:?}"));
            if step == Step::Done || step == Step::Cancelled {
                finished = Some(step);
                break;
            }
            match draw.below(5) {
                // it stopped before it did anything, and asks again later
                0 => {}
                // the import broke off
                1 if step == Step::Copy => world.new = Side::Half,
                // it did it, and did not live to hear so: the next one may do it again
                2 if !matches!(step, Step::WaitUntil(_) | Step::OpenNew | Step::Release) => {
                    world.does(step);
                    world.does(step);
                }
                _ => world.does(step),
            }
        }
        let owner = match (finished, order.wish) {
            (Some(Step::Done), Wish::Move) => B,
            (Some(Step::Cancelled), Wish::Cancel) => A,
            other => panic!("seed {seed}: it ended as {other:?}: {world:?}"),
        };
        assert_eq!(world.map, MapSays::In(owner), "seed {seed}");
        let (its, others) = if owner == A {
            (world.old, world.new)
        } else {
            (world.new, world.old)
        };
        assert!(matches!(its, Side::Open { .. }), "seed {seed}: {world:?}");
        assert_eq!(others, Side::Nothing, "seed {seed}: a copy is left");
    }
}

/// The copy is from before a write: it is made again, and the map never names a group with old rows.
#[test]
fn a_copy_that_differs_is_not_what_arrives() {
    let seen = |old: u64, new: NewSide| Seen {
        map: MOVING,
        old: OldSide::Held(rows(old)),
        new,
        today: day(0),
    };
    let step = |seen: Seen| next_step(&order(Wish::Move), &seen);
    assert_eq!(step(seen(2, NewSide::Copy(rows(1)))), Ok(Step::DiscardCopy));
    assert_eq!(step(seen(2, NewSide::Part)), Ok(Step::DiscardCopy));
    assert_eq!(step(seen(2, NewSide::Copy(rows(2)))), Ok(Step::SignArrived));
    // the same rows, and the old group takes writes again: they can be old in a second
    let open = Seen {
        old: OldSide::Open,
        ..seen(2, NewSide::Copy(rows(2)))
    };
    assert_eq!(step(open), Ok(Step::Hold));
}

/// Every view that cannot be: a person has to look, and no row is deleted.
#[test]
fn a_view_that_makes_no_sense_stops_the_move() {
    let held = OldSide::Held(rows(1));
    let copy = NewSide::Copy(rows(1));
    let open = NewSide::Open(day(0));
    let cases = [
        (
            Wish::Cancel,
            MapSays::In(B),
            held,
            copy,
            MoveError::TooLateToCancel,
        ),
        (
            Wish::Move,
            MapSays::In(C),
            held,
            copy,
            MoveError::OtherMap(MapSays::In(C)),
        ),
        (
            Wish::Move,
            MapSays::Moving { from: A, to: C },
            held,
            copy,
            MoveError::OtherMap(MapSays::Moving { from: A, to: C }),
        ),
        (
            Wish::Move,
            MapSays::In(B),
            held,
            NewSide::Nothing,
            MoveError::NewGroupIsEmpty,
        ),
        (
            Wish::Move,
            MapSays::In(B),
            held,
            NewSide::Part,
            MoveError::NewGroupIsEmpty,
        ),
        (
            Wish::Move,
            MapSays::In(B),
            OldSide::Open,
            open,
            MoveError::BothOpen,
        ),
        (Wish::Move, MOVING, held, open, MoveError::BothOpen),
        (
            Wish::Cancel,
            MapSays::In(A),
            OldSide::Open,
            open,
            MoveError::BothOpen,
        ),
        (
            Wish::Move,
            MOVING,
            OldSide::Gone,
            copy,
            MoveError::OldGroupIsEmpty,
        ),
    ];
    for (wish, map, old, new, why) in cases {
        let seen = Seen {
            map,
            old,
            new,
            today: day(100),
        };
        assert_eq!(next_step(&order(wish), &seen), Err(why), "{seen:?}");
    }
}

#[test]
fn an_account_moves_once_at_a_time_and_only_three_move() {
    let groups = [A, B];
    let of = |n: u8| MoveOrder {
        account: account(n),
        ..order(Wish::Move)
    };
    let mut book = MoveBook::new();
    let writable = AccountState::Writable;
    assert_eq!(book.start(of(1), writable, &groups), Ok(()));
    assert_eq!(
        book.start(of(1), writable, &groups),
        Err(NotStarted::AlreadyMoving)
    );
    let same = MoveOrder { to: A, ..of(2) };
    assert_eq!(
        book.start(same, writable, &groups),
        Err(NotStarted::SameGroup)
    );
    let unknown = MoveOrder { to: C, ..of(2) };
    assert_eq!(
        book.start(unknown, writable, &groups),
        Err(NotStarted::UnknownGroup(C))
    );
    for state in [AccountState::Deleting, AccountState::Archived] {
        assert_eq!(
            book.start(of(2), state, &groups),
            Err(NotStarted::NotNow(state))
        );
    }
    assert_eq!(book.start(of(2), AccountState::Locked, &groups), Ok(()));
    assert_eq!(book.start(of(3), AccountState::ReadOnly, &groups), Ok(()));
    assert_eq!(book.open().count(), MAX_OPEN_MOVES);
    assert_eq!(
        book.start(of(4), writable, &groups),
        Err(NotStarted::TooMany)
    );
    book.after(&account(1), &Step::DeleteOld);
    assert_eq!(book.open().count(), 3, "it is not over yet");
    book.after(&account(1), &Step::Done);
    assert_eq!(book.start(of(4), writable, &groups), Ok(()));
}

/// Calling it off changes the wish, until the account has arrived. Then the move goes on to its end.
#[test]
fn a_move_that_arrived_is_not_called_off() {
    let mut book = MoveBook::new();
    book.start(order(Wish::Move), AccountState::Writable, &[A, B])
        .unwrap();
    assert_eq!(
        book.cancel(&account(9), MOVING),
        Err(NotCancelled::NotMoving)
    );
    assert_eq!(
        book.cancel(&account(1), MapSays::In(B)),
        Err(NotCancelled::TooLate)
    );
    assert_eq!(book.open().next(), Some(&order(Wish::Move)));
    assert_eq!(book.cancel(&account(1), MOVING), Ok(order(Wish::Cancel)));
    assert_eq!(book.open().next(), Some(&order(Wish::Cancel)));
}
