//! Those who come without an account: somebody who guesses the password of a link, and somebody who has the address
//! of a request and sends files into it.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use azlin_content::PackName;
use azlin_escalate_e56::{below, bytes_of, check, Dice, Fault};
use azlin_linkpass::guesses::{
    Door, DoorKey, Guesses, TooMany, Visitor, GUESSES_OF_ALL, GUESSES_OF_ONE,
};
use azlin_linkpass::{register, Record};
use azlin_regbase::{
    new_key_suite, AccountId, DropId, LeaderTime, MemberId, RequestId, SealPublic, Sent,
};
use azlin_requests::{
    adopt, receive, Adopted, Coming, Counted, DropRow, Known, Listed, Noted, Received, LATER_LEAST,
};
use azlin_seams::ByteCount;
use azlin_spaces::{Actor, FileRequest, RequestRow};
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::pwhash::KdfCost;
use azul_crypto::Policy;

const HOUR: u64 = 3_600;
/// Some Monday. No clock is read.
const START: u64 = 1_800_000_000;

/// What the servers say to somebody who tries a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Right,
    Wrong,
    TooMany(TooMany),
}

/// The servers, as far as the password of a link goes: they count first and look at the password after it.
struct Servers {
    guesses: Guesses,
    door: Door,
    record: Record,
}

impl Servers {
    fn new(door: Door, record: Record) -> Servers {
        Servers {
            guesses: Guesses::new(10_000),
            door,
            record,
        }
    }

    fn hear(&mut self, visitor: Visitor, proof: &[u8; 32], now: u64) -> Said {
        match self.guesses.take(visitor, self.door, now) {
            Err(too_many) => Said::TooMany(too_many),
            Ok(taken) if self.record.verify(proof) => {
                self.guesses.right(taken);
                Said::Right
            }
            Ok(_) => Said::Wrong,
        }
    }
}

fn visitor(number: u64) -> Visitor {
    let mut bytes = [0; 16];
    for (to, from) in bytes.iter_mut().zip(number.to_be_bytes()) {
        *to = from;
    }
    Visitor::from_bytes(bytes)
}

/// The most passwords of this list that were looked at in any stretch of one hour.
fn most_in_an_hour(times: &[u64]) -> usize {
    let in_the_hour_from = |start: u64| {
        let until = start.saturating_add(HOUR);
        times
            .iter()
            .filter(|at| **at >= start && **at < until)
            .count()
    };
    times
        .iter()
        .map(|start| in_the_hour_from(*start))
        .max()
        .unwrap_or(0)
}

/// Sixty computers guess at one link for a day, sometimes one after the other and sometimes all at once, with pauses
/// after which they may think that they were forgotten. The one who knows the password opens the link in between.
#[test]
fn a_day_of_guessing_at_a_link_brings_little() -> Result<(), Fault> {
    let mut dice = Dice::new(5_001);
    let cheap = KdfCost {
        memory_kib: 64,
        passes: 1,
        lanes: 1,
    };
    let url_key = bytes_of(&mut dice)?;
    let policy = Policy::strongest();
    let (record, answer) = register(&policy, "apfel baum", &url_key, cheap, &mut dice)
        .map_err(Fault::at("the password of the link"))?;
    let door = Door::Link(DoorKey::from_bytes(bytes_of(&mut dice)?));
    let mut servers = Servers::new(door, record);

    let mut looked_at: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut now = START;
    while now < START + 24 * HOUR {
        now += match below(&mut dice, 400)? {
            0 => below(&mut dice, 2 * HOUR)?,
            1..=150 => below(&mut dice, 10)?,
            _ => 0,
        };
        let who = below(&mut dice, 60)?;
        let guess = bytes_of(&mut dice)?;
        match servers.hear(visitor(who), &guess, now) {
            Said::Wrong => looked_at.entry(who).or_default().push(now),
            Said::TooMany(TooMany { until, .. }) => {
                check("he hears when he may go on", until > now)?;
                check("and that is within the hour", until <= now + HOUR)?;
            }
            Said::Right => return Err(Fault::new("a guess of random bytes was right")),
        }
        // Somebody with the password comes from elsewhere. He takes no try from anybody.
        let left = servers.guesses.left(visitor(who), door, now);
        match servers.hear(visitor(1_000), &answer.proof, now) {
            Said::Right => {}
            Said::TooMany(_) => {}
            Said::Wrong => return Err(Fault::new("the right password was wrong")),
        }
        let after = servers.guesses.left(visitor(who), door, now);
        check("a right password costs nobody a try", left == after)?;
    }

    // The hour of a visitor begins with his first try. So at the end of one hour and the beginning of the next he has
    // two times five, and never more.
    let of_one = usize::try_from(GUESSES_OF_ONE).map_err(Fault::at("a small number"))?;
    let of_all = usize::try_from(GUESSES_OF_ALL).map_err(Fault::at("a small number"))?;
    for (who, times) in &looked_at {
        let most = most_in_an_hour(times);
        check(&format!("visitor {who}: {most}"), most <= 2 * of_one)?;
        check("the whole day of one", times.len() <= 25 * of_one)?;
    }
    let mut all: Vec<u64> = looked_at.into_values().flatten().collect();
    all.sort_unstable();
    let most = most_in_an_hour(&all);
    check(&format!("all together: {most}"), most <= 2 * of_all)?;
    check("somebody guessed at all", all.len() > of_all)
}

/// Two links, and one of them is not there. Whoever tries passwords at both hears the same from both, word for word
/// and to the second, however long he goes on. Otherwise he would learn which addresses are links.
#[test]
fn a_link_that_is_not_there_answers_like_one_that_is() -> Result<(), Fault> {
    let mut dice = Dice::new(5_002);
    let of_the_servers: [u8; 32] = bytes_of(&mut dice)?;
    let nobody = Record::of_nobody(&of_the_servers, b"abcdefghijkl")
        .map_err(Fault::at("the record of a link that is not there"))?;
    // A record that was made with the password of somebody: the same form, and other bytes at the end.
    let mut real = nobody.to_bytes();
    let stored: [u8; 32] = bytes_of(&mut dice)?;
    real.truncate(real.len() - stored.len());
    real.extend_from_slice(&stored);
    let real = Record::from_bytes(&real).map_err(Fault::at("the record of a link"))?;

    let key = DoorKey::from_bytes(bytes_of(&mut dice)?);
    let mut there = Servers::new(Door::Link(key), real);
    let mut not_there = Servers::new(Door::Nowhere(key), nobody);
    let mut heard = [0_u32; 2];
    let mut now = START;
    for _ in 0..3_000 {
        now += match below(&mut dice, 200)? {
            0 => below(&mut dice, HOUR)?,
            _ => below(&mut dice, 5)?,
        };
        let who = visitor(below(&mut dice, 80)?);
        let guess = bytes_of(&mut dice)?;
        let (one, other) = (
            there.hear(who, &guess, now),
            not_there.hear(who, &guess, now),
        );
        check(&format!("{one:?} and {other:?}"), one == other)?;
        match one {
            Said::Wrong => heard[0] += 1,
            Said::TooMany(_) => heard[1] += 1,
            Said::Right => return Err(Fault::new("a guess of random bytes was right")),
        }
        // He asks for the salt again. A salt that changes would be the answer to his question.
        let again = Record::of_nobody(&of_the_servers, b"abcdefghijkl")
            .map_err(Fault::at("the same record again"))?;
        check(
            "the salt stays",
            again.challenge() == not_there.record.challenge(),
        )?;
    }
    check(
        "both answers were heard",
        heard.iter().all(|times| *times > 100),
    )
}

/// A request that takes seven files and 20 MiB from everybody, for a day.
fn a_request(dice: &mut Dice) -> Result<RequestRow, Fault> {
    let seed = bytes_of(dice)?;
    let (key, _) =
        kem_keygen_from_seed(new_key_suite(), &seed).map_err(Fault::at("the key of a request"))?;
    Ok(RequestRow {
        request: FileRequest {
            request: RequestId::from_bytes(bytes_of(dice)?),
            key: SealPublic::new(key.suite, key.bytes)
                .map_err(Fault::at("the key of a request"))?,
            writer: None,
            expires: Some(LeaderTime::from_secs(START + 24 * HOUR)),
            most_files: NonZeroU32::new(7).ok_or_else(|| Fault::new("seven is not 0"))?,
            most_bytes: ByteCount::mib(20),
        },
        made_at: LeaderTime::from_secs(START),
        by: Actor {
            account: AccountId::from_bytes([1; 16]),
            member: MemberId::from_bytes([2; 16]),
        },
        set_at: LeaderTime::from_secs(START),
        ended_at: None,
    })
}

fn drop_id(number: u64) -> DropId {
    let mut bytes = [0; 16];
    for (to, from) in bytes.iter_mut().zip(number.to_be_bytes()) {
        *to = from;
    }
    DropId::from_bytes(bytes)
}

/// Something that a stranger sends: an id that he may have used before, a length that may not be true, and the name
/// of a first piece that may not be there.
fn something(dice: &mut Dice, request: RequestId) -> Result<Coming, Fault> {
    let lengths = [
        0,
        1,
        LATER_LEAST.get() - 1,
        LATER_LEAST.get(),
        ByteCount::mib(3).get(),
        ByteCount::mib(20).get(),
        ByteCount::mib(20).get() + 1,
        u64::MAX - 1,
        u64::MAX,
    ];
    let which = usize::try_from(below(dice, 9)?).map_err(Fault::at("a small number"))?;
    let length = lengths
        .get(which)
        .copied()
        .ok_or_else(|| Fault::new("a length"))?;
    let number = below(dice, 40)?;
    Ok(Coming {
        sent: Sent {
            request: match below(dice, 20)? {
                0 => RequestId::from_bytes(bytes_of(dice)?),
                _ => request,
            },
            drop: drop_id(number),
            length,
            hash: PackName::from_bytes([u8::try_from(below(dice, 3)?).unwrap_or(0); 32]),
        },
        first: match below(dice, 3)? {
            0 => None,
            _ => Some(drop_id(below(dice, 40)?)),
        },
    })
}

/// Counts the files and the bytes in the plainest way: a first piece is a file, a later one has at least 1 MiB.
fn count_again<'a>(pieces: impl Iterator<Item = &'a Coming>) -> (u64, u128) {
    pieces.fold((0, 0), |(files, bytes), piece| match piece.first {
        None => (files + 1, bytes + u128::from(piece.sent.length)),
        Some(_) => {
            let length = piece.sent.length.max(LATER_LEAST.get());
            (files, bytes + u128::from(length))
        }
    })
}

fn fits(row: &RequestRow, (files, bytes): (u64, u128)) -> bool {
    files <= u64::from(row.request.most_files.get())
        && bytes <= u128::from(row.request.most_bytes.get())
}

fn as_listed(row: &DropRow) -> Listed {
    Listed {
        sent: row.what.sent,
        first: row.what.first,
        at: row.at,
    }
}

/// Strangers send for more than a day whatever they like. What comes in never is more than the request takes, and the
/// device that fetches it comes to the same numbers without believing the servers.
#[test]
fn strangers_never_put_more_into_a_request_than_it_takes() -> Result<(), Fault> {
    let mut refused = 0;
    for number in 0..40 {
        let mut dice = Dice::new(5_100 + number);
        let request = a_request(&mut dice)?;
        let mut rows: Vec<DropRow> = Vec::new();
        let mut counted = Counted::default();
        let mut now = START;
        for _ in 0..300 {
            now += below(&mut dice, 700)?;
            let coming = something(&mut dice, request.request.request)?;
            let find = |id: DropId| rows.iter().find(|row| row.what.sent.drop == id);
            let here = coming.sent.request == request.request.request;
            let known = Known {
                request: here.then_some(&request),
                counted,
                same_id: find(coming.sent.drop).filter(|_| here),
                first: coming.first.and_then(find),
            };
            match receive(known, coming, None, LeaderTime::from_secs(now)) {
                Received::Now { row, counted: with } => {
                    check("in time", now < START + 24 * HOUR)?;
                    check("the id is new", find(coming.sent.drop).is_none())?;
                    let first = coming.first.map(find);
                    check(
                        "a later piece has a first one",
                        first.is_none_or(|found| found.is_some_and(|row| row.what.first.is_none())),
                    )?;
                    check("the row says what came", row.what == coming)?;
                    rows.push(row);
                    counted = with;
                }
                Received::Already { row } => {
                    check("it is the same piece", row.what == coming)?;
                    check("and it lies here", rows.contains(&row))?;
                }
                Received::Refused(_) => refused += 1,
            }
            let again = count_again(rows.iter().map(|row| &row.what));
            check("it fits", fits(&request, again))?;
            let same = again == (u64::from(counted.files), u128::from(counted.bytes.get()));
            check("the servers count what is there", same)?;
        }

        // Now the device, which has the member list and nobody's word.
        let mut own = Counted::default();
        for row in &rows {
            match adopt(Some(&request), own, Noted::No, &as_listed(row), None) {
                Adopted::TakeIn(with) => own = with,
                other => return Err(Fault(format!("a file that came in: {other:?}"))),
            }
        }
        check("the device counts the same", own == counted)?;
    }
    check("much was refused", refused > 5_000)
}

/// The servers were taken over and list whatever strangers sent, without a limit. The device still takes in no more
/// than the request says, and the rest waits for a manager.
#[test]
fn a_device_keeps_to_the_limits_when_the_servers_do_not() -> Result<(), Fault> {
    let mut by_hand = 0;
    for number in 0..40 {
        let mut dice = Dice::new(5_200 + number);
        let request = a_request(&mut dice)?;
        let mut own = Counted::default();
        let mut taken: Vec<Coming> = Vec::new();
        for _ in 0..300 {
            let coming = something(&mut dice, request.request.request)?;
            let at = START + below(&mut dice, 30 * HOUR)?;
            let listed = Listed {
                sent: coming.sent,
                first: coming.first,
                at: LeaderTime::from_secs(at),
            };
            match adopt(Some(&request), own, Noted::No, &listed, None) {
                Adopted::TakeIn(with) => {
                    check("in time", at < START + 24 * HOUR)?;
                    let here = coming.sent.request == request.request.request;
                    check("for this request", here)?;
                    own = with;
                    taken.push(coming);
                }
                Adopted::ByHand(_) => by_hand += 1,
                Adopted::DeleteAgain => {
                    return Err(Fault::new("a file that nobody has seen to is deleted"));
                }
            }
            check("it fits", fits(&request, count_again(taken.iter())))?;
        }
    }
    check("much waits for a manager", by_hand > 5_000)
}
