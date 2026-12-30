//! The team log is a real one, signed with real keys. Only the servers are missing: what they would take is put into the log here.

use azlin_client::enroll::NewAccount;
use azlin_seams::AccountKind;
use azlin_teamlog::Wipe;
use azlin_wire::verbs::{TeamChange, TeamRow};
use azul_storage::footprint::Allow;

use super::*;
use crate::state::StateDir;

const DAY: u64 = 86_400;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// Anna's account, opened on a laptop, and what the servers have of its log.
fn anna() -> (NewAccount, TeamLog) {
    let new = NewAccount::draw(AccountKind::Personal, at(0), &mut OsEntropy).unwrap();
    let mut log = TeamLog::new(new.account(), TrustedKeys::none());
    let opens = new.first_change(WayForm::ForTests, &mut OsEntropy).unwrap();
    takes(&mut log, Some(&opens), at(0));
    (new, log)
}

/// The servers take a change, or say that there is no new one.
fn takes(log: &mut TeamLog, change: Option<&TeamChange>, time: Stamp) {
    let mut seq = log.next();
    let entries = change.map_or(&[][..], |change| change.entries.as_slice());
    let rows = entries.iter().map(|entry| {
        let row = TeamRow {
            seq: seq.unwrap(),
            time,
            entry: entry.clone(),
        };
        seq = row.seq.next();
        row
    });
    let rows: Vec<TeamRow> = rows.collect();
    log.take(&rows, time).unwrap();
}

fn way_of(new: &NewAccount) -> WayBack {
    let owner = WayOwner {
        account: new.account(),
        member: new.member(),
    };
    WayBack::by_code(&owner, new.paper(), WayForm::ForTests, at(0)).unwrap()
}

/// If the new laptop took "it stands in the log" for "it counts", it would ask for the files two days too early, and Anna would hear only that
/// she is signed out. RED when the wait does not count, and when a computer that is out is told to wait.
#[test]
fn a_computer_that_came_with_the_paper_counts_after_two_days_and_the_others_are_out_at_once() {
    let (anna, mut log) = anna();
    let new = OwnDevice::draw(&mut OsEntropy).unwrap();
    assert!(matches!(stands(&log, at(1), &new), Ok(Stands::NotThere)));

    let out = OldDevices::Out { wipe: Wipe::Keep };
    let team = log.at(at(1));
    let comes = way_of(&anna).bring_in(&team, &new, out, at(1), &mut OsEntropy);
    takes(&mut log, Some(&comes.unwrap()), at(1));

    let two_days = at(1 + 2 * DAY);
    let Ok(Stands::Waits { until }) = stands(&log, at(2), &new) else {
        panic!("the new laptop does not wait");
    };
    assert_eq!(until, two_days);
    let old = stands(&log, at(2), anna.first_device());
    assert!(matches!(old, Err(Fault::Paper(NotByPaper::SaidNo))));

    // The clock of a computer ends no wait: the log was read before, and somebody can have said no since.
    assert!(matches!(
        stands(&log, two_days, &new),
        Ok(Stands::Waits { .. })
    ));
    takes(&mut log, None, two_days);
    assert!(matches!(stands(&log, two_days, &new), Ok(Stands::Counts)));
}

/// The program ends after the entry was sent, and the answer is lost. If the next start drew other keys, the account would have a computer that
/// nobody has, and the one that Anna has would wait for ever.
#[test]
fn the_keys_of_the_first_day_are_the_keys_of_the_third_day() {
    let place = std::env::temp_dir().join(format!("azlin-way-back-{}", std::process::id()));
    let state = StateDir::open(&place).unwrap();
    let folder = AccountFolder::of(&state.allowing_plain_secrets(Allow::PlainSecrets));
    let (one, other) = (address_of(&anna().0), address_of(&anna().0));
    let draw = || Ok(OwnDevice::draw(&mut OsEntropy)?);

    let first = folder.begin_back(&one, draw).unwrap().id();
    assert_eq!(folder.begin_back(&one, draw).unwrap().id(), first);
    assert_eq!(here(&folder).unwrap(), Here::Back(one));
    // Somebody else's paper finds the folder taken, and leaves the keys in it alone.
    assert_eq!(
        folder.begin_back(&other, draw).err(),
        Some(Fault::HasAccount)
    );
    assert_eq!(folder.forgets_back(&other), Err(Fault::NoAccount));
    assert_eq!(folder.own_device(&one).unwrap().id(), first);

    // Somebody in the account has said no to these keys. The next try is another computer for everybody.
    folder.forgets_back(&one).unwrap();
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert_ne!(folder.begin_back(&one, draw).unwrap().id(), first);
    std::fs::remove_dir_all(&place).unwrap();
}

fn address_of(new: &NewAccount) -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = new.account();
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match azlin_client::first::AzlinText::read(&line).unwrap() {
        azlin_client::first::AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}
