//! "You are out": what a device needs to see before it believes that, and what it does not believe.
//!
//! In each test the servers sign any head. They have no key of a person's device.

use azlin_chain::Running;
use azlin_guest_proof::testkit::{
    device, group, invitation, member, seal_key, Company, NoSuchEntry, Servers, Space, A_WEEK,
};
use azlin_guest_proof::{
    show_out, show_out_of_a_space, show_request, Disk, Heads, MadeBy, Me, NoProof, NotShown,
    OrderedBy, Out, OutOfSpace, OwnList, OwnLog, Reader, RightEntries, RowSays, What, WhoIsWrong,
};
use azlin_regbase::{document_verifier, Place, RequestId, Way};
use azlin_seams::{ChainSeq, DeviceId, Epoch, MemberId, SignatureVerifier, Span, Stamp};
use azlin_spaces::{Authority, FileRequest, GrantRole, GrantTo, Grantee, Payer, SpaceOp};
use azlin_teamlog::{entry_hash, DecodedEntry, GroupRole, Op, Role, Signer, WayKeys, Which, Wipe};
use azlin_wire::values::{CertificateBytes, List, Setting};
use azlin_wire::verbs::{RightProof, SpaceEntry, TeamEntry};

/// Anna and her laptop.
const ANNA: Me = Me {
    device: device_number(4),
    member: member_number(4),
};

const fn device_number(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

const fn member_number(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// Carl (3) is an administrator, Anna (4) and Dora (5) are plain members. Carl was one of them for a week.
fn company() -> Company {
    let mut company = Company::new(1);
    company.lets_in(1, 3, Role::Member, &[]);
    company.lets_in(1, 4, Role::Member, &[]);
    company.lets_in(1, 5, Role::Member, &[]);
    company.gets_role(3, Role::Admin);
    company
}

fn takes_the_laptop(wipe: Wipe) -> Op {
    Op::DeviceRemove {
        which: Which::One {
            device: ANNA.device,
        },
        wipe,
    }
}

/// What an honest node finds for Anna's laptop.
fn shown(company: &Company, says: RowSays) -> Result<RightEntries, NotShown<NoSuchEntry>> {
    let signatures = document_verifier();
    let mut read = |place| company.entry_at(place);
    show_out(
        &company.settled(),
        &ANNA,
        says,
        (&signatures, company.now()),
        &mut read,
    )
}

/// What stands where the certificate of the servers' key belongs. In this crate nobody reads it: whoever calls the check has looked at the heads before.
fn certificate() -> CertificateBytes {
    CertificateBytes::new(vec![1]).expect("a short one")
}

/// The proof with the heads that the servers sign for it.
fn signed(company: &Company, servers: &Servers, entries: RightEntries) -> RightProof {
    let proof = entries.with_heads(company.head(servers), None, certificate());
    proof.expect("few entries")
}

fn with(proof: &RightProof, team: Vec<TeamEntry>) -> RightProof {
    RightProof {
        team: List::new(team).expect("few entries"),
        ..proof.clone()
    }
}

/// Asks somebody who has just heard the time from the servers.
fn with_heads<T>(
    company: &Company,
    servers: &Servers,
    proof: &RightProof,
    ask: impl FnOnce(&Heads<'_>) -> T,
) -> T {
    let time = servers.time(company.now());
    let running = Running::since_the_start(Span::ZERO);
    let account = company.account();
    let team = proof.team_head.check(account, servers.documents());
    let team = team.expect("signed").fresh(&time, running).expect("of now");
    let Setting::Is(head) = &proof.space_head else {
        panic!("a proof about a space has two heads");
    };
    let space = head.check(account, head.told().space, servers.documents());
    let space = space.expect("signed").fresh(&time, running);
    ask(&Heads {
        team,
        space: space.expect("of now"),
    })
}

/// What Anna's laptop says. `read` is the company as it was when the laptop read the log last.
fn laptop(
    company: &Company,
    servers: &Servers,
    proof: &RightProof,
    read: Option<&Company>,
) -> Result<Out, NoProof> {
    let signatures = document_verifier();
    let read = read.map(|read| (read.read_so_far(), read.now()));
    let reader = Reader {
        account: company.account(),
        signatures: &signatures,
        own: read.as_ref().map(|(read, signed)| OwnLog {
            team: &read.state,
            log: read,
            signed: *signed,
        }),
        list: None,
        passkeys: None,
    };
    let head = proof
        .team_head
        .check(company.account(), servers.documents());
    reader.out_of_the_account(&ANNA, proof, head.expect("signed"))
}

/// An entry that no honest server would take. `along` are the devices that sign beside, and `at` is the time that the signer
/// writes into it.
struct MadeUp {
    signer: Signer,
    key: u8,
    along: Vec<u8>,
    at: Stamp,
    op: Op,
}

/// The same, of this device with its own key.
fn of_device(by: u8, along: &[u8], at: Stamp, op: Op) -> MadeUp {
    MadeUp {
        signer: Signer::Device(device(by)),
        key: by,
        along: along.to_vec(),
        at,
        op,
    }
}

/// An entry behind the end of the log that says it is from device `by`, signed with the key of device `key`, and a head
/// that names it.
fn made_up(company: &Company, servers: &Servers, (by, key): (u8, u8), op: Op) -> RightProof {
    let entry = of_device(by, &[], company.now(), op);
    all_made_up(company, servers, vec![MadeUp { key, ..entry }])
}

/// Entries behind the end of the log, and a head of now that names the last one.
fn all_made_up(company: &Company, servers: &Servers, entries: Vec<MadeUp>) -> RightProof {
    let mut last = company.place();
    let mut team: Vec<TeamEntry> = company.entries().cloned().collect();
    for new in entries {
        let entry = DecodedEntry {
            account: company.account(),
            seq: last.seq.next().expect("a short log"),
            prev: last.hash,
            at: new.at,
            epoch: last.restores,
            signer: new.signer,
            op: new.op,
            names: None,
        };
        let along: Vec<DeviceId> = new.along.iter().map(|n| device(*n)).collect();
        let sent = company.signed(&entry, &device(new.key), &along);
        last.seq = entry.seq;
        last.hash = entry_hash(sent.entry.as_bytes());
        team.push(sent);
    }
    let mut head = company.head_with(company.head(servers).told().state);
    head.place = last;
    RightProof {
        team: List::new(team).expect("few entries"),
        space: List::new(Vec::new()).expect("none"),
        team_head: servers.sign(head),
        space_head: Setting::Unset,
        certificate: certificate(),
    }
}

/// Carl takes Anna's laptop out. The laptop hears `revoked`, checks the entries, and says that it was Carl. It never read
/// anything itself in the first case, and everything up to a week before in the second one.
#[test]
fn a_device_that_is_out_checks_who_took_it_out() {
    let servers = Servers::default();
    let mut company = company();
    let before = company.clone();
    company.adds(3, &[], takes_the_laptop(Wipe::Keep));
    let last = company.place();
    // Other people go on.
    company.lets_in(1, 6, Role::Member, &[]);

    let entries = shown(&company, RowSays::Keep).expect("an entry of Carl");
    assert_eq!(entries.entry, last);
    // Dora and the one who came later have to do with none of it.
    assert_eq!(entries.team.len(), 7);
    let proof = signed(&company, &servers, entries);
    for read in [None, Some(&before)] {
        let out = laptop(&company, &servers, &proof, read).expect("a right proof");
        assert_eq!(out.entry, last);
        assert_eq!(out.by, OrderedBy::Member(member(3)));
        assert_eq!(out.what, What::Device { disk: Disk::Keep });
    }
}

/// Anna is an administrator, so Carl and the owner sign together that her laptop is out. Before the owner has signed, somebody has
/// invited a trainee, and the owner's laptop puts the order into an entry of its own. Anna's laptop says that it was Carl, with the
/// time that he wrote down.
#[test]
fn a_device_hears_who_gave_an_order_that_another_one_has_put_in() {
    let servers = Servers::default();
    let mut company = company();
    company.gets_role(4, Role::Admin);
    company.asks_for(2);
    let before = company.clone();
    let order = company.order(3, takes_the_laptop(Wipe::Keep));
    company.adds(1, &[], invitation(6, Role::Member, [].into()));
    company.carries(1, &order, &[1]);
    let last = company.place();

    let entries = shown(&company, RowSays::Keep).expect("the order of Carl");
    assert_eq!(entries.entry, last);
    let proof = signed(&company, &servers, entries);
    for read in [None, Some(&before)] {
        let out = laptop(&company, &servers, &proof, read).expect("a right proof");
        assert_eq!(out.entry, last);
        assert_eq!(out.by, OrderedBy::Member(member(3)));
        assert_eq!(out.at, order.at);
        assert_eq!(out.what, What::Device { disk: Disk::Keep });
    }
}

/// Without the finger of a person an order to delete everything waits a day, and the laptop counts that day itself.
#[test]
fn an_order_without_a_passkey_deletes_a_day_later() {
    let servers = Servers::default();
    let mut company = company();
    company.adds(3, &[], takes_the_laptop(Wipe::Erase));
    company.waits(A_WEEK);
    let entries = shown(&company, RowSays::Erase).expect("an entry of Carl");
    let proof = signed(&company, &servers, entries);
    let out = laptop(&company, &servers, &proof, None).expect("a right proof");
    let disk = Disk::EraseInADay;
    assert_eq!(out.what, What::Device { disk });
}

/// Carl's computer has a program on it that orders to delete everything on Anna's laptop. The owner sees the notice and stops
/// it. The laptop stays out, and its files stay too.
#[test]
fn a_stopped_order_deletes_nothing() {
    let servers = Servers::default();
    let mut company = company();
    company.adds(3, &[], takes_the_laptop(Wipe::Erase));
    let order = company.place();
    company.adds(1, &[], Op::Stop { entry: order });
    company.waits(A_WEEK);
    let entries = shown(&company, RowSays::Keep).expect("both entries");
    assert_eq!(entries.entry, order);
    let proof = signed(&company, &servers, entries);
    let out = laptop(&company, &servers, &proof, None).expect("a right proof");
    assert_eq!(out.what, What::Device { disk: Disk::Keep });
}

/// Somebody has taken over all servers. He tells the computers of the company to delete everything, and has no entry that a
/// person has signed.
#[test]
fn a_server_alone_erases_no_device() {
    let servers = Servers::default();
    let company = company();
    let place = company.place().seq.next().expect("a short log");
    let says = |proof: &RightProof| {
        let mut heard = Vec::new();
        for read in [None, Some(&company)] {
            heard.push(laptop(&company, &servers, proof, read).expect_err("nobody signed it"));
        }
        heard
    };

    // An order "of Carl" with a key that the servers made up.
    let of_carl = made_up(&company, &servers, (3, 77), takes_the_laptop(Wipe::Erase));
    for why in says(&of_carl) {
        assert_eq!(why, NoProof::BadSignature { place });
        assert_eq!(why.who_is_wrong(), WhoIsWrong::TheStorage);
    }
    // A device of theirs that nobody has let in.
    let unknown = made_up(&company, &servers, (77, 77), takes_the_laptop(Wipe::Erase));
    for why in says(&unknown) {
        assert_eq!(why, NoProof::SignerNotShown { place });
    }
    // A true log in which nobody took the laptop out.
    let quiet = RightProof {
        team_head: company.head(&servers),
        ..with(&of_carl, company.entries().cloned().collect())
    };
    for why in says(&quiet) {
        assert_eq!(why, NoProof::NotAsked);
    }
    // Another company, in which the servers have every key. Its number is made of the key in its first entry.
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.adds(1, &[], takes_the_laptop(Wipe::Erase));
    let other = RightProof {
        team_head: company.head(&servers),
        ..with(&of_carl, theirs.entries().cloned().collect())
    };
    for why in says(&other) {
        assert!(matches!(why, NoProof::AnotherAccount { .. }), "{why:?}");
    }
    // Another head than the one that was checked.
    let signatures = document_verifier();
    let reader = Reader {
        account: company.account(),
        signatures: &signatures,
        own: None,
        list: None,
        passkeys: None,
    };
    let head = quiet
        .team_head
        .check(company.account(), servers.documents());
    let why = reader.out_of_the_account(&ANNA, &of_carl, head.expect("signed"));
    assert_eq!(why, Err(NoProof::HeadNotSigned));
}

/// Dora is a member like every other one, and works together with the servers. She signs that Anna's laptop is out.
#[test]
fn a_member_who_is_no_admin_ends_nothing() {
    let servers = Servers::default();
    let company = company();
    let place = company.place().seq.next().expect("a short log");
    let proof = made_up(&company, &servers, (5, 5), takes_the_laptop(Wipe::Erase));
    for read in [None, Some(&company)] {
        let why = laptop(&company, &servers, &proof, read).expect_err("she may not");
        assert_eq!(why, NoProof::NoRight { place });
    }
}

/// Dora's laptop was taken out. The servers show that entry to Anna's.
#[test]
fn an_order_about_somebody_else_ends_nothing() {
    let servers = Servers::default();
    let mut company = company();
    let of_dora = Op::DeviceRemove {
        which: Which::One { device: device(5) },
        wipe: Wipe::Erase,
    };
    company.adds(1, &[], of_dora);
    let proof = RightProof {
        team: List::new(company.entries().cloned().collect()).expect("few entries"),
        space: List::new(Vec::new()).expect("none"),
        team_head: company.head(&servers),
        space_head: Setting::Unset,
        certificate: certificate(),
    };
    let why = laptop(&company, &servers, &proof, None).expect_err("it is about Dora");
    assert_eq!(why, NoProof::NotAsked);
    // The honest node finds nothing for Anna either.
    let nothing = shown(&company, RowSays::Keep).expect_err("she is there");
    assert!(matches!(nothing, NotShown::NoEntry { .. }));
}

/// The laptop was in a drawer when Carl became an administrator. That he became one stands in the proof.
#[test]
fn an_admin_who_became_one_later_counts() {
    let servers = Servers::default();
    let mut company = Company::new(1);
    company.lets_in(1, 3, Role::Member, &[]);
    company.lets_in(1, 4, Role::Member, &[]);
    let in_the_drawer = company.clone();
    company.gets_role(3, Role::Admin);
    company.adds(3, &[], takes_the_laptop(Wipe::Keep));
    let entries = shown(&company, RowSays::Keep).expect("an entry of Carl");
    let proof = signed(&company, &servers, entries);
    let out = laptop(&company, &servers, &proof, Some(&in_the_drawer));
    assert_eq!(out.expect("a right proof").by, OrderedBy::Member(member(3)));
}

/// Carl was let go, and the laptop has read that. A month later he signs with his old phone that Anna's laptop is out, and
/// the servers leave out of the proof that he is gone.
#[test]
fn an_administrator_who_was_let_go_orders_nothing() {
    let servers = Servers::default();
    let mut company = company();
    company.takes_out(3);
    company.adds(1, &[], Op::MemberSuspend { member: member(5) });
    let place = company.place().seq.next().expect("a short log");
    let mut proof = made_up(&company, &servers, (3, 3), takes_the_laptop(Wipe::Erase));
    let is_out = |sent: &TeamEntry| {
        let mut all = company.log();
        let known = all.find(|(known, _)| *known == sent);
        known.is_some_and(|(_, entry)| matches!(entry.op, Op::MemberRemove { .. }))
    };
    let shown: Vec<TeamEntry> = proof.team.as_slice().to_vec();
    let shown = shown.into_iter().filter(|sent| !is_out(sent)).collect();
    proof = with(&proof, shown);
    let why = laptop(&company, &servers, &proof, Some(&company));
    let why = why.expect_err("he was gone");
    assert_eq!(why, NoProof::SignerWasOut { place });
}

/// The order that makes Dora an administrator.
fn dora_becomes_an_admin() -> Op {
    Op::MemberRole {
        member: member(5),
        role: Role::Admin,
        admin_scope: None,
    }
}

/// The owner works together with the servers. He makes Dora an administrator, and a minute later she takes Anna's laptop out.
/// In the log Dora has to wait for seven days. The owner writes last week into his entry, and that does not help him: the
/// laptop has read the log today, and there Dora was none.
#[test]
fn an_admin_of_today_takes_out_nobodys_laptop() {
    let servers = Servers::default();
    let mut company = company();
    let today = company.now();
    let place = company.place().seq.next().and_then(ChainSeq::next);
    let place = place.expect("a short log");
    let last_week = Stamp::from_secs(today.as_secs() - A_WEEK);
    let lies = |company: &Company, given: Stamp| {
        let role = of_device(1, &[], given, dora_becomes_an_admin());
        let order = of_device(5, &[], company.now(), takes_the_laptop(Wipe::Erase));
        all_made_up(company, &servers, vec![role, order])
    };
    let read = company.clone();
    for (given, read) in [
        (today, None),
        (today, Some(&read)),
        (last_week, Some(&read)),
    ] {
        let why = laptop(&company, &servers, &lies(&company, given), read);
        assert_eq!(why, Err(NoProof::NoRight { place }));
    }
    // A week later nobody can see the difference any more. The owner could have taken the laptop out himself.
    company.waits(A_WEEK);
    let out = laptop(&company, &servers, &lies(&company, today), Some(&read));
    assert_eq!(out.expect("a week later").by, OrderedBy::Member(member(5)));
}

/// Anna is an administrator, and whoever takes out her laptop needs a second one beside him. The owner makes one up: a friend
/// to whom he gives the role, or "a new telephone of Carl". The laptop counts only whom it knows.
#[test]
fn one_administrator_does_not_become_two() {
    let servers = Servers::default();
    let mut company = company();
    company.gets_role(4, Role::Admin);
    company.asks_for(2);
    let read = company.clone();
    let since = company.now();
    company.waits(2 * A_WEEK);
    let next = company.place().seq.next();
    let place = next.and_then(ChainSeq::next).expect("a short log");
    let with = |helps: Op, along: u8| {
        let first = of_device(1, &[], since, helps);
        let order = takes_the_laptop(Wipe::Erase);
        let order = of_device(1, &[along], company.now(), order);
        let proof = all_made_up(&company, &servers, vec![first, order]);
        laptop(&company, &servers, &proof, Some(&read))
    };
    let not_enough = Err(NoProof::NoRight { place });
    assert_eq!(with(dora_becomes_an_admin(), 5), not_enough);
    assert_eq!(with(company.device_add(3, 33), 33), not_enough);
    // Carl himself, with the telephone that the laptop knows.
    let out = with(company.device_add(3, 33), 3).expect("two people");
    assert_eq!(out.by, OrderedBy::Member(member(1)));
}

/// The owner lets in "a new laptop of Anna", which stands on his own desk, and with that one he takes her laptop out. She is
/// an administrator, so he needs a second one for it.
#[test]
fn a_device_that_an_owner_let_in_is_not_the_word_of_its_member() {
    let servers = Servers::default();
    let mut company = company();
    company.gets_role(4, Role::Admin);
    company.asks_for(2);
    let read = company.clone();
    let since = company.now();
    company.waits(2 * A_WEEK);
    let next = company.place().seq.next();
    let place = next.and_then(ChainSeq::next).expect("a short log");
    let let_in_by = |by: u8| {
        let new = of_device(by, &[], since, company.device_add(4, 44));
        let order = of_device(44, &[], company.now(), takes_the_laptop(Wipe::Erase));
        let proof = all_made_up(&company, &servers, vec![new, order]);
        laptop(&company, &servers, &proof, Some(&read))
    };
    assert_eq!(let_in_by(1), Err(NoProof::NoRight { place }));
    let out = let_in_by(4).expect("her own");
    assert_eq!(out.by, OrderedBy::Member(member(4)));
}

/// Anna has lost her laptop. Carl lets in a new one for her, and with that she tells the lost one to delete its files. She is no
/// administrator, so Carl could order that alone.
#[test]
fn a_lost_laptop_hears_of_the_new_one() {
    let servers = Servers::default();
    let mut company = company();
    let lost = company.clone();
    company.adds(3, &[], company.device_add(4, 44));
    company.waits(A_WEEK);
    company.adds(44, &[], takes_the_laptop(Wipe::Erase));
    company.waits(A_WEEK);
    let entries = shown(&company, RowSays::Erase).expect("an entry of Anna");
    let proof = signed(&company, &servers, entries);
    for read in [None, Some(&lost)] {
        let out = laptop(&company, &servers, &proof, read).expect("a right proof");
        assert_eq!(out.by, OrderedBy::Member(member(4)));
        let disk = Disk::EraseInADay;
        assert_eq!(out.what, What::Device { disk });
    }
}

/// Carl is thrown out, and as he was an administrator that waits for a day. The laptop has read the log a week later. Then Carl
/// signs an order and writes the hour into it in which he was still there.
#[test]
fn nobody_orders_something_for_yesterday() {
    let servers = Servers::default();
    let mut company = company();
    company.takes_out(3);
    let (_, thrown_out) = company.log().last().expect("an entry");
    let an_hour_later = Stamp::from_secs(thrown_out.at.as_secs() + 3600);
    let place = company.place().seq.next().expect("a short log");
    let order = of_device(3, &[], an_hour_later, takes_the_laptop(Wipe::Erase));
    let proof = all_made_up(&company, &servers, vec![order]);
    let said = laptop(&company, &servers, &proof, Some(&company));
    assert_eq!(said, Err(NoProof::SignerWasOut { place }));
}

/// The order with which Anna gets the paper with the key number `paper`, as her set number `number`.
fn writes_a_paper(company: &Company, number: u32, paper: u8) -> Op {
    let keys = WayKeys {
        sign: company.signer(&device(paper)),
        seal: seal_key(paper),
    };
    Op::RecoverySet {
        member: ANNA.member,
        number: Epoch::new(number).expect("not 0"),
        ways: [(Way::Code, keys)].into(),
    }
}

const PAPER: Signer = Signer::Recovery {
    member: ANNA.member,
    way: Way::Code,
};

/// Anna has written a new paper code, and somebody finds the old paper. He signs with it that her laptop is out. The laptop has
/// read that the old one is good for nothing.
#[test]
fn an_old_paper_ends_nothing() {
    let servers = Servers::default();
    let mut company = company();
    for (number, paper) in [(1, 61), (2, 62)] {
        let ways = writes_a_paper(&company, number, paper);
        company.adds(4, &[], ways);
        // One device alone waits for 30 days with it.
        company.waits(5 * A_WEEK);
    }
    let place = company.place().seq.next().expect("a short log");
    let with_paper = |key: u8| {
        let order = MadeUp {
            signer: PAPER,
            key,
            along: Vec::new(),
            at: company.now(),
            op: takes_the_laptop(Wipe::Keep),
        };
        let proof = all_made_up(&company, &servers, vec![order]);
        laptop(&company, &servers, &proof, Some(&company))
    };
    assert_eq!(with_paper(61), Err(NoProof::NoRight { place }));
    let out = with_paper(62).expect("the newest paper");
    assert_eq!(out.by, OrderedBy::WayBack);
}

/// A thief has a copy of Anna's paper. He brought in a laptop with it, and the owner has stopped that. Now somebody who has
/// the servers helps him: the paper orders all devices of Anna to delete everything. Her laptop has read that the paper is
/// barred, and keeps its files. When the thief writes a later day into the order it is the same.
#[test]
fn a_barred_paper_erases_nothing() {
    let servers = Servers::default();
    let mut company = company();
    company.adds(4, &[], writes_a_paper(&company, 1, 61));
    // One device alone waits for 30 days with it.
    company.waits(5 * A_WEEK);
    let before = company.clone();
    company.adds_signed(PAPER, 61, &[], company.device_add(4, 90));
    let entry = company.place();
    company.adds(1, &[], Op::Stop { entry });

    let hears = |read: &Company, (paper, at): (u8, Stamp)| {
        let erases = MadeUp {
            signer: PAPER,
            key: paper,
            along: Vec::new(),
            at,
            op: Op::DeviceRemove {
                which: Which::All {
                    member: ANNA.member,
                },
                wipe: Wipe::Erase,
            },
        };
        let mut last = company.clone();
        last.waits(9 * A_WEEK);
        let proof = all_made_up(&last, &servers, vec![erases]);
        laptop(&company, &servers, &proof, Some(read))
    };
    let place = company.place().seq.next().expect("a short log");
    let later = Stamp::from_secs(company.now().as_secs() + 8 * A_WEEK);
    for at in [company.now(), later] {
        let heard = hears(&company, (61, at));
        assert_eq!(heard, Err(NoProof::NoRight { place }));
    }
    // A laptop that has not read of the thief goes by the paper.
    let out = hears(&before, (61, company.now())).expect("the paper is good");
    assert_eq!(out.by, OrderedBy::WayBack);

    // Eight weeks later the laptop reads the log once more. The bar is over, and the paper counts again.
    let mut read = company.clone();
    read.waits(8 * A_WEEK);
    let out = hears(&read, (61, read.now())).expect("the bar is over");
    let disk = Disk::EraseInADay;
    assert_eq!(out.what, What::Device { disk });
}

/// A server leaves one entry out. Whichever it is, the rest shows nothing.
#[test]
fn a_proof_with_a_missing_entry_is_no_proof() {
    let servers = Servers::default();
    let mut company = company();
    company.adds(3, &[], takes_the_laptop(Wipe::Keep));
    let entries = shown(&company, RowSays::Keep).expect("an entry of Carl");
    let proof = signed(&company, &servers, entries);
    let whole = proof.team.as_slice().to_vec();
    for missing in 0..whole.len() {
        let mut rest = whole.clone();
        rest.remove(missing);
        let said = laptop(&company, &servers, &with(&proof, rest), None);
        assert!(
            said.is_err(),
            "without the entry number {missing}: {said:?}"
        );
    }
    // Two of them changed their places.
    let mut turned = whole.clone();
    turned.swap(1, 3);
    let said = laptop(&company, &servers, &with(&proof, turned), None);
    assert!(matches!(said, Err(NoProof::OutOfOrder { .. })), "{said:?}");
    // The node does not read one of them: it shows nothing, and never a shorter proof.
    let signatures = document_verifier();
    let mut read = |place: ChainSeq| {
        if place == ChainSeq::new(1) {
            Err(NoSuchEntry)
        } else {
            company.entry_at(place)
        }
    };
    let says = (&signatures as &dyn SignatureVerifier, company.now());
    let nothing = show_out(&company.settled(), &ANNA, RowSays::Keep, says, &mut read);
    assert_eq!(nothing, Err(NotShown::Entry(NoSuchEntry)));
}

const INVOICES: RequestId = RequestId::from_bytes([8; 16]);

fn request(key: u8) -> FileRequest {
    FileRequest {
        request: INVOICES,
        key: seal_key(key),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    }
}

fn grants(to: GrantTo, role: GrantRole) -> SpaceOp {
    SpaceOp::Grant {
        to,
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

fn request_shown(company: &Company, space: &Space) -> Result<RightEntries, NotShown<NoSuchEntry>> {
    let signatures = document_verifier();
    show_request(
        &company.settled(),
        space.state(),
        &INVOICES,
        (&signatures, company.now()),
        &mut |place| company.entry_at(place),
        &mut |place| space.entry_at(place),
    )
}

fn of_space(
    company: &Company,
    space: &Space,
    servers: &Servers,
    entries: RightEntries,
) -> RightProof {
    let heads = (company.head(servers), space.head(company, servers));
    let proof = entries.with_heads(heads.0, Some(heads.1), certificate());
    proof.expect("few entries")
}

/// What Bob says, who may only send files: he has read neither of the lists.
fn bob(
    company: &Company,
    space: &Space,
    servers: &Servers,
    proof: &RightProof,
) -> Result<MadeBy, NoProof> {
    let signatures = document_verifier();
    let reader = Reader {
        account: company.account(),
        signatures: &signatures,
        own: None,
        list: None,
        passkeys: None,
    };
    with_heads(company, servers, proof, |heads| {
        reader.who_made(space.id(), &INVOICES, proof, heads)
    })
}

/// Bob may send invoices and see nothing else. He sends them only when a manager of the space has signed the key.
#[test]
fn a_key_without_a_managers_entry_gets_no_file() {
    let servers = Servers::default();
    let company = company();
    let mut space = Space::new(&company, 1, 7);
    let to = GrantTo::Member(member(3));
    space.adds(
        &company,
        1,
        Authority::Manager,
        grants(to, GrantRole::Manager),
    );
    let without = space.clone();
    space.adds(
        &company,
        3,
        Authority::Manager,
        SpaceOp::RequestSet(request(1)),
    );

    let entries = request_shown(&company, &space).expect("an entry of Carl");
    let proof = of_space(&company, &space, &servers, entries);
    let made = bob(&company, &space, &servers, &proof).expect("a right proof");
    assert_eq!((made.by, made.request), (member(3), request(1)));

    // The servers have a key of their own. Dora helps them, who may read in the space.
    let shows = |sent: SpaceEntry, before: &Space| {
        let mut all: Vec<SpaceEntry> = proof.space.as_slice().to_vec();
        all.pop();
        all.push(sent);
        let mut head = *before.head(&company, &servers).told();
        let hash = azlin_spaces::entry_hash(all.last().expect("one").entry.as_bytes());
        head.place = Place {
            seq: head.place.seq.next().expect("a short list"),
            hash,
            ..head.place
        };
        let proof = RightProof {
            // The whole log of the team, so that Dora stands in it too.
            team: List::new(company.entries().cloned().collect()).expect("few entries"),
            space: List::new(all).expect("few entries"),
            space_head: Setting::Is(servers.sign(head)),
            ..proof.clone()
        };
        bob(&company, before, &servers, &proof).expect_err("no manager signed it")
    };
    let theirs = without.next(&company, 5, SpaceOp::RequestSet(request(66)));
    let place = ChainSeq::new(2);
    assert_eq!(shows(theirs, &without), NoProof::NoRight { place });
    // The entry of Carl with another key in it.
    let mut turned = without.next(&company, 3, SpaceOp::RequestSet(request(66)));
    turned.signatures = proof.space.as_slice()[2].signatures.clone();
    assert_eq!(shows(turned, &without), NoProof::BadSignature { place });
}

/// A request that has ended is not shown, and neither is one that never was.
#[test]
fn an_ended_request_is_not_shown() {
    let company = company();
    let mut space = Space::new(&company, 1, 7);
    let not_there = |said: Result<RightEntries, NotShown<NoSuchEntry>>| {
        assert!(matches!(said, Err(NotShown::NoEntry { .. })), "{said:?}");
    };
    not_there(request_shown(&company, &space));
    space.adds(
        &company,
        1,
        Authority::Manager,
        SpaceOp::RequestSet(request(1)),
    );
    let end = SpaceOp::RequestEnd { request: INVOICES };
    space.adds(&company, 1, Authority::Manager, end);
    not_there(request_shown(&company, &space));
}

/// The managers of the space are a group. Carl is in the one below it, and the head of that group has put him there.
#[test]
fn a_manager_through_a_group_is_shown() {
    let servers = Servers::default();
    let mut company = Company::new(1);
    company.lets_in(1, 3, Role::Member, &[]);
    company.lets_in(1, 5, Role::Member, &[]);
    company.makes_group(1, None);
    company.makes_group(2, Some(1));
    company.puts(5, 1, true);
    // Dora looks after the upper group, and so after the one below it.
    let looks_after = Op::GroupRole {
        group: group(1),
        member: member(5),
        role: GroupRole::Admin,
        ends: None,
    };
    company.adds(1, &[], looks_after);
    let puts_carl = Op::GroupMember {
        group: group(2),
        member: member(3),
        present: true,
    };
    company.adds(5, &[], puts_carl);

    let mut space = Space::new(&company, 1, 7);
    let to = GrantTo::Group(group(1));
    space.adds(
        &company,
        1,
        Authority::Manager,
        grants(to, GrantRole::Manager),
    );
    space.adds(
        &company,
        3,
        Authority::Manager,
        SpaceOp::RequestSet(request(1)),
    );
    let entries = request_shown(&company, &space).expect("all that shows it");
    let proof = of_space(&company, &space, &servers, entries);
    let made = bob(&company, &space, &servers, &proof).expect("a right proof");
    assert_eq!(made.by, member(3));

    // Each entry of the log of the team is needed.
    let whole = proof.team.as_slice().to_vec();
    for missing in 0..whole.len() {
        let mut rest = whole.clone();
        rest.remove(missing);
        let said = bob(&company, &space, &servers, &with(&proof, rest));
        assert!(
            said.is_err(),
            "without the entry number {missing}: {said:?}"
        );
    }
}

/// Dora signs that she is in the group of the managers. No member of the company takes that entry, and Bob cannot know it: he
/// sees that she had no right to it.
#[test]
fn nobody_puts_himself_into_a_group() {
    let servers = Servers::default();
    let mut company = company();
    company.makes_group(1, None);
    company.puts(3, 1, true);
    let mut space = Space::new(&company, 1, 7);
    let to = GrantTo::Group(group(1));
    space.adds(
        &company,
        1,
        Authority::Manager,
        grants(to, GrantRole::Manager),
    );
    space.adds(
        &company,
        5,
        Authority::Manager,
        SpaceOp::RequestSet(request(66)),
    );
    let puts_herself = Op::GroupMember {
        group: group(1),
        member: member(5),
        present: true,
    };
    let place = company.place().seq.next().expect("a short log");
    let team = made_up(&company, &servers, (5, 5), puts_herself);
    let entries = (0..3).map(|n| space.entry_at(ChainSeq::new(n)).expect("three entries"));
    let proof = RightProof {
        space: List::new(entries.collect()).expect("few entries"),
        space_head: Setting::Is(space.head(&company, &servers)),
        ..team
    };
    let said = bob(&company, &space, &servers, &proof);
    assert_eq!(said, Err(NoProof::NoRight { place }));
}

/// What Anna's laptop says of the space, which it has read up to `read`.
fn out_of_the_space(
    company: &Company,
    space: &Space,
    servers: &Servers,
    proof: &RightProof,
    read: Option<&Space>,
) -> Result<OutOfSpace, NoProof> {
    let signatures = document_verifier();
    let (log, list) = (company.read_so_far(), read.map(Space::read_so_far));
    let reader = Reader {
        account: company.account(),
        signatures: &signatures,
        own: Some(OwnLog {
            team: &log.state,
            log: &log,
            signed: company.now(),
        }),
        list: list.as_ref().map(|list| OwnList {
            space: &list.state,
            log: list,
        }),
        passkeys: None,
    };
    with_heads(company, servers, proof, |heads| {
        reader.out_of_a_space(space.id(), &Grantee::Member(member(4)), proof, heads)
    })
}

/// Anna is in the space herself and as a member of a group. She is out when both have ended.
#[test]
fn somebody_is_out_of_a_space_when_every_way_in_has_ended() {
    let servers = Servers::default();
    let mut company = company();
    company.makes_group(1, None);
    company.puts(4, 1, true);
    let mut space = Space::new(&company, 1, 7);
    let (herself, sales) = (GrantTo::Member(member(4)), GrantTo::Group(group(1)));
    let lets_in = |to| grants(to, GrantRole::Editor);
    space.adds(&company, 1, Authority::Manager, lets_in(herself));
    space.adds(&company, 1, Authority::Manager, lets_in(sales));
    let before = space.clone();
    let shows = |space: &Space| {
        let signatures = document_verifier();
        show_out_of_a_space(
            &company.settled(),
            space.state(),
            &Grantee::Member(member(4)),
            (&signatures, company.now()),
            &mut |place| company.entry_at(place),
            &mut |place| space.entry_at(place),
        )
    };
    let ends = |to: GrantTo| SpaceOp::Revoke {
        grantee: to.grantee(),
    };

    space.adds(&company, 1, Authority::Manager, ends(herself));
    let still = shows(&space).expect_err("she is in the group");
    assert!(matches!(still, NotShown::NoEntry { .. }));

    // Carl manages nothing here, and he is an administrator of the account.
    space.adds(&company, 3, Authority::AdminRevoke, ends(sales));
    let entries = shows(&space).expect("both entries");
    assert_eq!(entries.space.len(), 3);
    let proof = of_space(&company, &space, &servers, entries);
    let out = out_of_the_space(&company, &space, &servers, &proof, Some(&before));
    let out = out.expect("a right proof");
    assert_eq!((out.by, out.entry.seq), (member(3), ChainSeq::new(4)));

    // A server shows only that her own right has ended.
    let mut half = proof.space.as_slice().to_vec();
    half.pop();
    let half = RightProof {
        space: List::new(half).expect("few entries"),
        ..proof.clone()
    };
    let said = out_of_the_space(&company, &space, &servers, &half, Some(&before));
    assert_eq!(said, Err(NoProof::NotAsked));
    // A device that has never read the list has no files of the space.
    let said = out_of_the_space(&company, &space, &servers, &proof, None);
    assert_eq!(said, Err(NoProof::OwnLogNotRead));
}
