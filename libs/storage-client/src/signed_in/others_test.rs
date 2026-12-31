//! What two devices read of a folder that two companies share: Anna's laptop has the log of the company with the folder, and
//! Carol's phone has the one of her own company. Every entry is a real one, signed with real keys, and the servers show the
//! rest with real proofs.

use azlin_chain::{ChainId, RestoreRow};
use azlin_guest_proof::testkit::{device, invitation, member, Company, Servers};
use azlin_guest_proof::KeyNow;
use azlin_known::Read;
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Epoch, KeyId, RestoreEpoch, Span};
use azlin_space_log::{Author, Home, Members, Position, Writer};
use azlin_spaces::{
    write_entry, EntryText, GrantRole, GrantTo, HistoryMode, Payer, SpaceKind, SpaceOp,
    SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{AppName, AppSpec, MemberKind, Op, Role, TrustedKeys};
use azlin_wire::{
    claimed::Claimed,
    refuse::{Missing, NotFound, ProofSent, Refusal, Revoked, WhatRevoked},
    values::{List as Row, SpaceEntryBytes},
    verbs::{SpaceEntry, SpaceRow, TeamRow},
};

use super::*;
use crate::signed_in::{
    after_restore::tests::{read, rows_of, signed},
    MemberList, TeamLog, Who,
};

const HOUR: u64 = 3600;
const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);

// The people, each with the first device of the same number. Anna has a second one.
const ANNA: u8 = 1;
const BOB: u8 = 5;
const MALLORY: u8 = 6;
/// It sorts the files of the folder and is no person.
const PROGRAM: u8 = 7;
const SECOND_LAPTOP: u8 = 11;
/// She is in the other company.
const CAROL: u8 = 3;

/// The two companies, the member list of the folder as the servers keep it, and the servers.
struct World {
    servers: Servers,
    ours: Company,
    theirs: Company,
    rows: Vec<SpaceRow>,
    last: Option<Hash48>,
    /// The restore that every signed head names, and its record.
    restore: RestoreEpoch,
    records: Arc<Restores>,
}

impl World {
    /// Anna makes the folder "Plans", lets in Bob, and Carol of the other company. Anna has no passkey, so that waits for a
    /// day. The day is over.
    fn new() -> World {
        let mut ours = Company::new(1);
        for n in [BOB, MALLORY] {
            ours.lets_in(ANNA, n, Role::Member, &[]);
        }
        ours.gets_a_device(ANNA, SECOND_LAPTOP);
        let mut theirs = Company::new(2);
        theirs.lets_in(1, CAROL, Role::Member, &[]);
        let mut world = World {
            servers: Servers::default(),
            ours,
            theirs,
            rows: Vec::new(),
            last: None,
            restore: RestoreEpoch::ZERO,
            records: Arc::default(),
        };
        world.waits(0);
        world.anna_orders(SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: member(ANNA),
            key_id: KeyId::from_bytes([1; 32]),
        });
        world.anna_orders(gives(GrantTo::Member(member(BOB)), GrantRole::Editor));
        let carol = GrantTo::Guest {
            account: world.theirs.account(),
            member: member(CAROL),
            first_entry: world.theirs.first_entry(),
            log: world.theirs.place(),
        };
        world.anna_orders(gives(carol, GrantRole::Editor));
        world.waits(25 * HOUR);
        world
    }

    fn now(&self) -> Stamp {
        self.ours.now().max(self.theirs.now())
    }

    /// Lets time go by. Afterwards it is the same time in both companies.
    fn waits(&mut self, seconds: u64) {
        let then = self.now().as_secs() + seconds;
        for company in [&mut self.ours, &mut self.theirs] {
            company.waits(then - company.now().as_secs());
        }
    }

    fn company(&self, account: AccountId) -> &Company {
        let mut both = [&self.ours, &self.theirs].into_iter();
        both.find(|company| company.account() == account)
            .expect("one of the two")
    }

    fn anna_orders(&mut self, op: SpaceOp) {
        let row = self.row(&self.ours, ANNA, self.ours.place(), op);
        self.takes(row);
    }

    /// The servers put this entry at the end of the list.
    fn takes(&mut self, (row, hash): (SpaceRow, Hash48)) {
        self.rows.push(row);
        self.last = Some(hash);
    }

    /// The next entry, signed with the key that device `by` has in this company. `team` is the place of the log of Anna's
    /// company that it names.
    fn row(&self, company: &Company, by: u8, team: Place, op: SpaceOp) -> (SpaceRow, Hash48) {
        let text = EntryText {
            space: PLANS,
            seq: ChainSeq::new(self.rows.len() as u64),
            prev: self.last.unwrap_or(Hash48::ZERO),
            epoch: RestoreEpoch::new(0),
            signer: device(by),
            team,
            op,
        };
        let written = write_entry(&text).expect("a short entry");
        let signatures = company.signs(&device(by), &SPACE_CHAIN_DOMAIN, &written);
        let bytes = text.preimage().expect("a short entry");
        let row = SpaceRow {
            seq: text.seq,
            time: self.now(),
            entry: SpaceEntry {
                entry: SpaceEntryBytes::new(bytes).expect("a short entry"),
                signatures: signatures.clone(),
                cosigners: Row::new(Vec::new()).expect("none"),
                passkeys: Row::new(Vec::new()).expect("none"),
            },
        };
        let entry = text.signed(signatures.as_bytes().to_vec(), Vec::new(), Vec::new());
        (row, entry.expect("a short entry").hash)
    }

    /// The storage burns down and comes back from a copy that has everything so far. The record has a row for the member list,
    /// and one for each team log that the list names.
    fn is_set_back(&mut self) {
        let logs = [&self.ours, &self.theirs].map(|company| {
            let place = company.place();
            (ChainId::team_log(company.account()), place.seq, place.hash)
        });
        let hash = self.last.expect("a first entry");
        let list = (ChainId::space(PLANS), self.place().space_chain.seq, hash);
        let ends = logs.into_iter().chain([list]);
        let rows = ends.map(|(chain, seq, hash)| RestoreRow::Chain {
            head: azlin_chain::Head { chain, seq, hash },
            before: self.restore,
        });
        let record = signed(1, &rows_of(rows));
        self.restore = record.epoch();
        self.records = read([record]);
    }

    /// This head as the servers sign it now.
    fn signs(&self, head: &TeamHead) -> Signed<TeamHead> {
        self.servers.sign(TeamHead {
            place: Place {
                restores: self.restore,
                ..head.place
            },
            ..*head
        })
    }

    fn carol(&self) -> Grantee {
        Grantee::External {
            account: self.theirs.account(),
            member: member(CAROL),
        }
    }

    /// Carol's phone, as it signs a file now. It has read the whole log of her company.
    fn carols_phone(&self) -> Author {
        Author {
            home: Home::Elsewhere {
                account: self.theirs.account(),
                log: self.theirs.place(),
            },
            member: member(CAROL),
            device: device(CAROL),
            signer: self.theirs.signer(&device(CAROL)).id(),
        }
    }

    /// The newest places of the member list and of the log of Anna's company.
    fn place(&self) -> Position {
        Position {
            space_chain: Place {
                seq: self.rows.last().expect("a first entry").seq,
                hash: self.last.expect("a first entry"),
                restores: RestoreEpoch::ZERO,
            },
            team_log: self.ours.place(),
        }
    }
}

fn gives(to: GrantTo, role: GrantRole) -> SpaceOp {
    SpaceOp::Grant {
        to,
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

/// What a device has that reads the log of this company now, by these records.
fn log_of(company: &Company, records: &Arc<Restores>) -> TeamLog {
    let rows = company.log().map(|(sent, entry)| TeamRow {
        seq: entry.seq,
        time: entry.at,
        entry: sent.clone(),
    });
    let rows: Vec<TeamRow> = rows.collect();
    let log = TeamLog::new(company.account(), TrustedKeys::none());
    let mut log = log.by(Arc::clone(records)).expect("every record");
    log.take(&rows, company.now()).expect("a right log");
    log
}

/// A device that reads the list, and asks the servers whenever something is missing.
struct Reader {
    team: TeamLog,
    list: MemberList,
    asked: Vec<ToAsk>,
}

impl Reader {
    fn anna(world: &World) -> Reader {
        let team = log_of(&world.ours, &world.records);
        Reader {
            list: MemberList::new(PLANS, &team),
            team,
            asked: Vec::new(),
        }
    }

    /// Her invitation names Anna's company and its first entry.
    fn carol(world: &World) -> Reader {
        let (account, first_entry) = (world.ours.account(), world.ours.first_entry());
        Reader {
            list: MemberList::of_another(PLANS, account, first_entry),
            team: log_of(&world.theirs, &world.records),
            asked: Vec::new(),
        }
    }

    /// The servers have named the restore. What was read before does not count any more.
    fn begins_anew(&mut self, world: &World) {
        let records = Arc::clone(&world.records);
        self.list = self.list.by(records).expect("every record");
    }

    /// Reads the own log and the list on to their ends.
    fn reads(&mut self, world: &World) -> Result<(), BadList> {
        self.team = log_of(world.company(self.team.account()), &world.records);
        for _ in 0..8 {
            let next = self.list.next().expect("a short list").get() as usize;
            match self.list.take(&world.rows[next..], &self.team, world.now()) {
                Err(BadList::AskFirst { who, .. }) => self.asks(world, &who),
                done => return done,
            }
        }
        panic!("the same questions again and again");
    }

    /// Honest servers answer.
    fn asks(&mut self, world: &World, questions: &BTreeSet<ToAsk>) {
        for question in questions {
            self.asked.push(*question);
            let (state, others) = self.list.with_others();
            let who = others
                .about(question, state)
                .expect("somebody to ask about");
            let company = world.company(question.account());
            let (head, proof) = company.answers(&world.servers, &who);
            let head = world.signs(head.told());
            let now = (
                world.servers.time(world.now()),
                Running::since_the_start(Span::ZERO),
            );
            let by = world.servers.documents();
            others
                .take(&who, &head, &proof, now, by)
                .expect("a right answer");
        }
    }

    /// Asks about the end of every wait.
    fn ends_waits(&mut self, world: &World) {
        let first: BTreeSet<ToAsk> = self.list.ended_wait(&self.team).into_iter().collect();
        self.asks(world, &first);
        for _ in 0..8 {
            match self.list.check_waits(&self.team) {
                Err(BadList::AskFirst { who, .. }) => self.asks(world, &who),
                done => return done.expect("a right list"),
            }
        }
        panic!("the same questions again and again");
    }

    fn who(&self, world: &World) -> Who {
        let records = Arc::clone(self.list.restores());
        Who::new(&self.team, &self.list, records, world.now()).expect("a right list")
    }

    /// Asks everything that is needed before somebody can say whether this author may write.
    fn asks_about(&mut self, world: &World, who: &mut Who, author: &Author, at: &Position) {
        for _ in 0..8 {
            let questions = who.ask(|lists| lists.to_ask(author, at));
            if questions.is_empty() {
                return;
            }
            self.asks(world, &questions.into_iter().collect());
            who.has_heard(&self.list);
        }
        panic!("the same questions again and again");
    }

    fn role(&self, world: &World, of: Grantee) -> Option<GrantRole> {
        let who = self.who(world);
        let grant = who.list().state().grant(&of)?;
        grant.is_active().then_some(grant.role)
    }
}

fn whose(company: &Company, n: u8) -> ToAsk {
    ToAsk::Device {
        account: company.account(),
        device: device(n),
    }
}

/// Carol leaves the folder. Her phone signs that, and it stands in no entry of Anna's company. Anna's laptop asks one
/// question about it, and reads on.
#[test]
fn a_guest_who_leaves_is_asked_about_once() {
    let mut world = World::new();
    let carol = world.carol();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    assert_eq!(anna.role(&world, carol), Some(GrantRole::Editor));
    // Nobody is asked about a guest who has signed nothing yet.
    assert_eq!(anna.asked, []);

    let leaves = SpaceOp::Revoke { grantee: carol };
    let row = world.row(&world.theirs, CAROL, world.ours.place(), leaves);
    world.takes(row);
    anna.reads(&world).expect("a right list");
    assert_eq!(anna.asked, [whose(&world.theirs, CAROL)]);
    assert_eq!(anna.role(&world, carol), None);
}

/// Somebody who has the servers wants Carol out. He signs that with a key of his own, under the number of her phone.
#[test]
fn nobody_else_leaves_in_the_name_of_a_guest() {
    let mut world = World::new();
    let carol = world.carol();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");

    let his = Company::new(3);
    let leaves = SpaceOp::Revoke { grantee: carol };
    let row = world.row(&his, CAROL, world.ours.place(), leaves);
    world.takes(row);
    let why = anna.reads(&world).expect_err("a forged entry");
    assert!(why.is_alarm(), "{why:?}");
    assert_eq!(anna.asked, [whose(&world.theirs, CAROL)]);
    assert_eq!(anna.role(&world, carol), Some(GrantRole::Editor));
}

/// Somebody who has the servers signs an order with a key of his own, under the number of Anna's second laptop. A guest could
/// have a device with the same number, so her first laptop asks. The servers keep silent about that, and it is an alarm all the
/// same. An order under a number that nobody has is none: a new device of the team can have it.
#[test]
fn silence_does_not_keep_an_alarm_back() {
    let world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let his = Company::new(3);
    for (number, is_alarm) in [(SECOND_LAPTOP, true), (99, false)] {
        let order = gives(GrantTo::Member(member(MALLORY)), GrantRole::Editor);
        let (row, _) = world.row(&his, number, world.ours.place(), order);
        let taken = anna.list.take(&[row], &anna.team, world.now());
        let Err(BadList::AskFirst { otherwise, .. }) = taken else {
            panic!("no question: {taken:?}");
        };
        let round = Round {
            asked: Vec::new(),
            silent: Some(NotDone::NoMapYet),
        };
        let why = round.stuck(List::Space(PLANS), *otherwise);
        let shown = matches!(&why, NotRead::List { why, .. } if why.is_alarm());
        assert_eq!(shown, is_alarm, "{number}: {why:?}");
    }
}

/// Anna asks about Carol, and her own credential ran out in between. That is no answer about Carol: she has to come back with a
/// new one. That the servers know nobody like Carol is one.
#[test]
fn a_refusal_of_the_one_who_asks_is_no_answer() {
    let round = |refused: Refusal| Round {
        asked: Vec::new(),
        silent: Some(NotDone::Refused(Claimed::of(refused))),
    };
    let revoked = Revoked {
        what: WhatRevoked::Device,
        proof: ProofSent::NotHere,
    };
    let ended = round(revoked.into()).end();
    assert!(matches!(ended, Err(NotRead::Asked(NotDone::Refused(_)))));
    let nobody = NotFound {
        what: Missing::Person,
    };
    assert_eq!(round(nobody.into()).end(), Ok(()));
    assert_eq!(Round::default().end(), Ok(()));
}

/// Anna's second laptop was stolen, and she has taken it out. The thief signs an order with it and names a place of the log at
/// which it was still there. That is an alarm at once, and no question whether the laptop belongs to a guest.
#[test]
fn an_own_device_that_was_taken_out_is_no_guest() {
    let mut world = World::new();
    let old = world.ours.place();
    world.ours.takes_out_device(ANNA, SECOND_LAPTOP);
    world.waits(HOUR);
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");

    let order = gives(GrantTo::Member(member(MALLORY)), GrantRole::Editor);
    let row = world.row(&world.ours, SECOND_LAPTOP, old, order);
    world.takes(row);
    let why = anna.reads(&world).expect_err("a stolen laptop");
    assert!(why.is_alarm(), "{why:?}");
    assert_eq!(anna.asked, []);
}

/// A program manages the folder beside Anna, and somebody has broken into the computer on which it runs. It signs that Mallory may write.
/// Nobody can ask a program whether it means that, so it lets in nobody. Both Anna's laptop and Carol's phone, which has only proofs about
/// the program, say that something is wrong.
#[test]
fn a_program_lets_in_nobody() {
    let mut world = World::new();
    let Op::MemberInvite {
        member: number,
        role,
        invite_hash,
        groups,
        ..
    } = invitation(PROGRAM, Role::Member, BTreeSet::new())
    else {
        panic!("an invitation");
    };
    let invited = Op::MemberInvite {
        member: number,
        kind: MemberKind::App,
        role,
        invite_hash,
        groups,
        app: Some(AppSpec {
            scopes: BTreeSet::from([AppName::new("drive").expect("a short name")]),
            expires_at: None,
        }),
    };
    world.ours.adds(ANNA, &[], invited);
    let joins = world.ours.join(PROGRAM, PROGRAM);
    world.ours.adds(PROGRAM, &[ANNA], joins);
    world.waits(HOUR);
    let program = GrantTo::Member(member(PROGRAM));
    world.anna_orders(gives(program, GrantRole::Manager));
    world.waits(25 * HOUR);
    let (mut anna, mut carol) = (Reader::anna(&world), Reader::carol(&world));
    for reader in [&mut anna, &mut carol] {
        reader.reads(&world).expect("a right list");
        reader.ends_waits(&world);
        let role = reader.role(&world, Grantee::Member(member(PROGRAM)));
        assert_eq!(role, Some(GrantRole::Manager));
    }

    let mallory = gives(GrantTo::Member(member(MALLORY)), GrantRole::Editor);
    let row = world.row(&world.ours, PROGRAM, world.ours.place(), mallory);
    world.takes(row);
    for mut reader in [anna, carol] {
        let why = reader.reads(&world).expect_err("an order of a program");
        assert!(why.is_alarm(), "{why:?}");
    }
}

/// Carol changes files in the folder until her company lets her go. Anna's laptop may not read the log of that company, and
/// finds it out all the same.
#[test]
fn a_guest_writes_until_his_company_lets_him_go() {
    let mut world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let (phone, at) = (world.carols_phone(), world.place());
    let mut who = anna.who(&world);
    let not_asked_yet = who.writer(&phone, &at);
    assert!(
        matches!(not_asked_yet, Read::NotKnown(_)),
        "{not_asked_yet:?}"
    );
    anna.asks_about(&world, &mut who, &phone, &at);
    let writer = who.writer(&phone, &at);
    assert!(matches!(writer, Read::Known(Writer::May(_))), "{writer:?}");

    world.theirs.takes_out(CAROL);
    world.waits(0);
    anna.reads(&world).expect("a right list");
    let phone = world.carols_phone();
    let mut who = anna.who(&world);
    anna.asks_about(&world, &mut who, &phone, &at);
    let writer = who.writer(&phone, &at);
    assert!(matches!(writer, Read::Known(Writer::MayNot)), "{writer:?}");
}

/// Carol has changed a file. Then Anna takes her out of the folder, and later Carol leaves her company too. Anna buys a new laptop, which reads
/// everything from the beginning. The file from the time when Carol was in the folder is there, and what her phone signs now is not taken.
#[test]
fn an_entry_of_a_former_guest_still_counts_on_a_new_device() {
    let mut world = World::new();
    let (phone, then) = (world.carols_phone(), world.place());
    world.anna_orders(SpaceOp::Revoke {
        grantee: world.carol(),
    });
    world.waits(HOUR);
    world.theirs.takes_out(CAROL);
    world.waits(0);

    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let mut who = anna.who(&world);
    for (at, may) in [(then, true), (world.place(), false)] {
        anna.asks_about(&world, &mut who, &phone, &at);
        let writer = who.writer(&phone, &at);
        let Read::Known(writer) = writer else {
            panic!("the servers have shown her: {writer:?}");
        };
        assert_eq!(matches!(writer, Writer::May(_)), may, "{at:?}: {writer:?}");
    }
}

/// Anna's laptop makes the next key of the folder. It seals that to the key which a device of Carol's has signed, and to none
/// while Carol's stolen laptop still has the newest one.
#[test]
fn the_next_key_goes_to_the_key_that_the_guest_has_signed() {
    let mut world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let mut who = anna.who(&world);
    let account = world.theirs.account();
    let carol = member(CAROL);
    let not_known = Read::NotKnown(Why::NoAnswer);
    let now = world.now();
    assert_eq!(who.key_of_guest(&account, &carol, now), not_known);

    // Only the guest is asked about. Bob's key stands in the log that Anna has read.
    let asks = |anna: &mut Reader, who: &mut Who, world: &World| {
        let (state, others) = anna.list.with_others();
        let ask = others.keys_to_ask(state, world.now());
        let of_carol = ToAsk::Member {
            account,
            member: carol,
        };
        assert_eq!(ask, [of_carol]);
        anna.asks(world, &ask.into_iter().collect());
        who.has_heard(&anna.list);
        let (state, others) = anna.list.with_others();
        assert_eq!(others.keys_to_ask(state, world.now()), []);
    };
    asks(&mut anna, &mut who, &world);
    let keys = world.theirs.member_keys(CAROL, Epoch::FIRST);
    let from = world.theirs.place().seq;
    let good = Read::Known(KeyNow::Good { keys: &keys, from });
    assert_eq!(who.key_of_guest(&account, &carol, now), good);

    let stolen = 33;
    world.theirs.gets_a_device(CAROL, stolen);
    world.theirs.takes_out_device(CAROL, stolen);
    world.waits(0);
    asks(&mut anna, &mut who, &world);
    let due = Read::Known(KeyNow::Due);
    assert_eq!(who.key_of_guest(&account, &carol, world.now()), due);

    let rekey = world.theirs.member_rekey(CAROL);
    world.theirs.adds(CAROL, &[], rekey);
    world.waits(HOUR);
    asks(&mut anna, &mut who, &world);
    let second = Epoch::FIRST.next().expect("a second number");
    let keys = world.theirs.member_keys(CAROL, second);
    let from = world.theirs.place().seq;
    let good = Read::Known(KeyNow::Good { keys: &keys, from });
    assert_eq!(who.key_of_guest(&account, &carol, world.now()), good);
}

/// The next key of the folder also says how far the log of Carol's company is known. Every device of the folder refuses an older
/// answer about that company from then on, so she cannot come back with an answer from before she left.
#[test]
fn the_next_key_says_how_far_the_company_of_a_guest_is_known() {
    let mut world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let mut who = anna.who(&world);
    let account = world.theirs.account();
    let now = |world: &World| BTreeMap::from([(account, world.theirs.place())]);
    // The order that has let her in names the first one.
    let first = now(&world);
    assert_eq!(who.places_of_guests(), first);

    world.theirs.gets_a_device(CAROL, 33);
    world.waits(0);
    assert_eq!(who.places_of_guests(), first);
    let carol = ToAsk::Member {
        account,
        member: member(CAROL),
    };
    anna.asks(&world, &BTreeSet::from([carol]));
    who.has_heard(&anna.list);
    assert_ne!(now(&world), first);
    assert_eq!(who.places_of_guests(), now(&world));

    // A company without a guest in the folder is not named.
    let leaves = SpaceOp::Revoke {
        grantee: world.carol(),
    };
    let row = world.row(&world.theirs, CAROL, world.ours.place(), leaves);
    world.takes(row);
    anna.reads(&world).expect("a right list");
    assert_eq!(anna.who(&world).places_of_guests(), BTreeMap::new());
}

/// The first order that let in somebody of the company says with which entry its log begins, and the servers have shown the
/// entries from there on. A second manager names another beginning by mistake. What was shown stays.
#[test]
fn the_beginning_of_a_company_stays_once_it_was_shown() {
    let world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let (phone, at) = (world.carols_phone(), world.place());
    let mut who = anna.who(&world);
    anna.asks_about(&world, &mut who, &phone, &at);

    let (_, others) = anna.list.with_others();
    others.begin(world.theirs.account(), Hash48::from_bytes([9; 48]));
    who.has_heard(&anna.list);
    let writer = who.writer(&phone, &at);
    assert!(matches!(writer, Read::Known(Writer::May(_))), "{writer:?}");
}

/// Carol's phone reads who is in the folder. It has no log of Anna's company, so the servers show it whose laptop signed the
/// list.
#[test]
fn a_guest_reads_the_list_of_the_other_company() {
    let mut world = World::new();
    let mut carol = Reader::carol(&world);
    carol.reads(&world).expect("a right list");
    assert_eq!(carol.asked, [whose(&world.ours, ANNA)]);
    carol.ends_waits(&world);
    let bob = Grantee::Member(member(BOB));
    assert_eq!(carol.role(&world, bob), Some(GrantRole::Editor));

    // She leaves. Her own phone stands in the log that she has.
    let me = world.carol();
    let leaves = SpaceOp::Revoke { grantee: me };
    let row = world.row(&world.theirs, CAROL, world.ours.place(), leaves);
    world.takes(row);
    carol.reads(&world).expect("a right list");
    assert_eq!(carol.role(&world, me), None);
}

/// A program on Anna's second laptop makes Mallory a manager. Without a passkey that waits for a day. When Anna takes the
/// laptop out in the evening, it never counts, and Carol's phone finds that out although nobody writes a word into the list.
#[test]
fn a_guest_asks_what_became_of_an_order_that_waited() {
    for (is_taken_out, role) in [(false, Some(GrantRole::Manager)), (true, None)] {
        let mut world = World::new();
        let order = gives(GrantTo::Member(member(MALLORY)), GrantRole::Manager);
        let row = world.row(&world.ours, SECOND_LAPTOP, world.ours.place(), order);
        world.takes(row);
        let mut carol = Reader::carol(&world);
        carol.reads(&world).expect("a right list");
        carol.ends_waits(&world);
        let mallory = Grantee::Member(member(MALLORY));
        assert_eq!(carol.role(&world, mallory), None);

        world.waits(HOUR);
        if is_taken_out {
            world.ours.takes_out_device(ANNA, SECOND_LAPTOP);
        }
        world.waits(25 * HOUR);
        carol.reads(&world).expect("a right list");
        let account = world.ours.account();
        let how_far = Some(ToAsk::HowFar { account });
        assert_eq!(carol.list.ended_wait(&carol.team), how_far);
        // Until somebody has shown it, the order still waits.
        assert_eq!(carol.role(&world, mallory), None);

        carol.ends_waits(&world);
        assert_eq!(carol.list.ended_wait(&carol.team), None);
        assert_eq!(carol.role(&world, mallory), role);
    }
}

/// The storage was set back while Anna's program runs. It has asked about Carol before, and the servers show her company with
/// heads that name the restore from then on. RED when the head of yesterday keeps the new ones out until the program is started
/// again, and when a head from before the restore still counts.
#[test]
fn after_a_restore_the_other_companies_are_shown_anew() {
    let mut world = World::new();
    let mut anna = Reader::anna(&world);
    anna.reads(&world).expect("a right list");
    let theirs = world.theirs.account();
    let who = WhoIs::Device {
        device: device(CAROL),
    };
    let (before, proof) = world.theirs.answers(&world.servers, &who);
    world.is_set_back();
    let after = world.signs(before.told());
    let shows = |others: &mut Others, head: &Signed<TeamHead>| {
        let running = Running::since_the_start(Span::ZERO);
        let now = (world.servers.time(world.now()), running);
        others.take(&who, head, &proof, now, world.servers.documents())
    };

    let (_, others) = anna.list.with_others();
    shows(others, &before).expect("a right answer");
    let not_read = shows(others, &after).expect_err("a restore that nobody has read about");
    assert_eq!(not_read.who_is_wrong(), WhoIsWrong::AskAgain);

    let mut others = others.by(Arc::clone(&world.records), world.restore);
    assert_eq!(others.signed(theirs), None);
    shows(&mut others, &before).expect_err("a head from before the restore");
    shows(&mut others, &after).expect("a right answer");
    assert_eq!(others.signed(theirs), Some(world.now()));
}

/// The storage was set back to a copy, and Anna and Carol go on with the folder. RED when the files of the other one are from
/// "somebody unknown" from then on, or when Carol cannot read any more who is in the folder.
#[test]
fn after_a_restore_a_guest_and_her_host_know_each_other() {
    let mut world = World::new();
    let (mut anna, mut carol) = (Reader::anna(&world), Reader::carol(&world));
    anna.reads(&world).expect("a right list");
    carol.reads(&world).expect("a right list");

    world.is_set_back();
    world.waits(HOUR);
    let at = world.place();
    let bobs_laptop = Author {
        home: Home::Here,
        member: member(BOB),
        device: device(BOB),
        signer: world.ours.signer(&device(BOB)).id(),
    };
    for (mut reader, author) in [(anna, world.carols_phone()), (carol, bobs_laptop)] {
        reader.begins_anew(&world);
        reader.reads(&world).expect("a right list");
        reader.ends_waits(&world);
        let mut who = reader.who(&world);
        reader.asks_about(&world, &mut who, &author, &at);
        let writer = who.writer(&author, &at);
        assert!(matches!(writer, Read::Known(Writer::May(_))), "{writer:?}");
    }
}
