//! What a server shows to somebody who has no right any more, and to somebody who sends files to a request.
//!
//! Whether a device believes it is tested in `azlin_guest_proof`, with real signatures. Each proof here went through the same check before it came
//! back, with the hashes that stand for signatures in these tests.

use azlin_contract::native::Right;
use azlin_creds::{certify, SeedSigner};
use azlin_guest_proof::testkit::Servers;
use azlin_regbase::{CredentialNonce, KeyEpoch, MetaGroupId, PolicyEpoch};
use azlin_seams::Hash48;
use azlin_spaces::{FileRequest, GrantRole, HistoryMode, SpaceOp};
use azlin_teamlog::{Op, Role, Which, Wipe};
use azlin_wire::values::Setting;

use super::super::spaces::bed::{self, *};
use super::super::spaces::NoMemory;
use super::*;
use crate::check::{About, Known, Reach};
use crate::testkit::{FaultyRead, SeededEntropy, FIRST_KEY};

fn who(n: u8) -> Who {
    Who {
        account: account(),
        member: member(n),
        device: Some(device(n)),
    }
}

/// The question of somebody whose credential was good yesterday.
fn asks(bed: &Bed, who: Who, about: About) -> Whether {
    Whether {
        asker: Asker::Known(Box::new(Known {
            who,
            nonce: CredentialNonce::from_bytes([1; 16]),
            signed_with: FIRST_KEY,
            rules: PolicyEpoch::new(1),
            place: bed.team_place(),
            reach: Reach::AllOfThePerson,
            since: at(bed.now),
            until: at(bed.now + 3_600),
            signed_in: None,
        })),
        right: Right::Read,
        about,
    }
}

fn hears(bed: &Bed, who: Who, about: About) -> Shown {
    let checks = checks(bed.teams, &NoMemory);
    let whether = asks(bed, who, about);
    let shown = of_an_end(&bed.reg, &checks, &whether, at(bed.now));
    shown.expect("a registry that answers")
}

fn proof(shown: Shown) -> Unsigned {
    match shown {
        Shown::Proof(proof) => *proof,
        Shown::NotHere(why) => panic!("no proof: {why}"),
    }
}

/// The certificate that the group gave to the key of these servers.
fn certificate(servers: &Servers) -> Certificate {
    let mut drawn = SeededEntropy::new(11);
    let identity = SeedSigner::generate(&mut drawn).expect("a key");
    let certificate = certify(
        &identity,
        MetaGroupId::FIRST,
        KeyEpoch::new(5),
        servers.key().clone(),
        LeaderTime::from_secs(0),
        LeaderTime::from_secs(86_400),
        &mut drawn,
    );
    certificate.expect("a certificate for a day")
}

fn is_not_here(shown: &Shown) -> bool {
    matches!(shown, Shown::NotHere(NotShown::NoEntry { .. }))
}

fn takes_out_the_laptop(n: u8) -> Op {
    Op::DeviceRemove {
        which: Which::One { device: device(n) },
        wipe: Wipe::Keep,
    }
}

fn list_place(bed: &Bed) -> Place {
    bed.places().space.expect("a list")
}

/// Alice takes Bob's laptop out. It gets her entry with the end of the log, whatever it asks for. Carol's laptop gets none.
#[test]
fn a_laptop_that_is_out_gets_the_entry_that_says_so() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    bed.team_adds(ALICE, &[], takes_out_the_laptop(BOB));
    let order = bed.team_place();
    // Other people go on.
    bed.puts(DAVE, SALES, true);

    for about in [About::Account, About::Space(SPACE)] {
        let proof = proof(hears(&bed, who(BOB), about));
        assert_eq!(proof.entry(), order);
        assert_eq!(proof.team.place, bed.team_place());
        assert_eq!(proof.space, None);
    }
    assert!(is_not_here(&hears(&bed, who(CAROL), About::Account)));
    // Nobody has ever heard of this one.
    let nobody = who(77);
    assert!(is_not_here(&hears(&bed, nobody, About::Account)));
}

/// Bob was taken out himself. An app of his has no device that could check something, so it hears the word alone.
#[test]
fn whoever_left_gets_the_entry_and_his_app_gets_none() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    bed.leaves(BOB);
    let order = bed.team_place();
    let proof = proof(hears(&bed, who(BOB), About::Account));
    assert_eq!(proof.entry(), order);
    let app = Who {
        device: None,
        ..who(BOB)
    };
    assert!(is_not_here(&hears(&bed, app, About::Space(SPACE))));
}

/// Carol could read in the space herself and as a member of "sales". She is out when both have ended, and not before.
#[test]
fn whoever_is_out_of_a_space_gets_the_last_entry_that_ended_a_right_of_his() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    bed.lets_in(bed::team_of(SALES), GrantRole::Viewer);
    let of_the_space = || About::Space(SPACE);
    assert!(is_not_here(&hears(&bed, who(CAROL), of_the_space())));
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    assert!(is_not_here(&hears(&bed, who(CAROL), of_the_space())));
    bed.does(ALICE, revoke(bed::team_of(SALES)), Vec::new());
    let last = list_place(&bed);
    bed.lets_in(person(DAVE), GrantRole::Viewer);

    let proof = proof(hears(&bed, who(CAROL), of_the_space()));
    assert_eq!(proof.entry(), last);
    assert_eq!(proof.team.place, bed.team_place());
    let space = proof.space.expect("a proof about a space");
    assert_eq!((space.space, space.place), (SPACE, list_place(&bed)));

    // Dave is in it, and Alice manages it. Nobody has a space with the other number.
    for n in [DAVE, ALICE] {
        assert!(is_not_here(&hears(&bed, who(n), of_the_space())));
    }
    let other = hears(&bed, who(CAROL), About::Space(OTHER_SPACE));
    assert!(is_not_here(&other));
}

/// Somebody without a credential, and another server, never had a right that could end.
#[test]
fn a_stranger_gets_no_proof() {
    let bed = Bed::new(HistoryMode::Full);
    let checks = checks(bed.teams, &NoMemory);
    for asker in [Asker::Stranger, Asker::OtherNode] {
        let whether = Whether {
            asker,
            right: Right::Read,
            about: About::Space(SPACE),
        };
        let shown = of_an_end(&bed.reg, &checks, &whether, at(bed.now));
        assert!(is_not_here(&shown.expect("a registry that answers")));
    }
}

fn makes_a_request(bed: &mut Bed, by: u8) -> Place {
    let request = FileRequest {
        request: INBOX,
        key: seal_public(DAVE),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    };
    bed.does(by, SpaceOp::RequestSet(request), Vec::new());
    list_place(bed)
}

fn request(bed: &Bed, request: &RequestId) -> Shown {
    let checks = checks(bed.teams, &NoMemory);
    let shown = of_request(&bed.reg, &checks, &account(), &SPACE, request, at(bed.now));
    shown.expect("a registry that answers")
}

/// Carol manages the space and opens a file request. The proof has her entry, the one with which Alice made her a manager, and the first one.
#[test]
fn whoever_sends_files_gets_the_entry_with_the_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(CAROL);
    let made = makes_a_request(&mut bed, CAROL);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let proof = proof(request(&bed, &INBOX));
    assert_eq!(proof.entry(), made);
    let space = proof.space.expect("a proof about a space");
    assert_eq!(space.place, list_place(&bed));

    let servers = Servers::default();
    let of_servers = certificate(&servers);
    let team = servers.sign(proof.team);
    let signed = proof
        .clone()
        .signed(team.clone(), Some(servers.sign(space)), &of_servers);
    let signed = signed.expect("the right heads");
    let sent = Certificate::decode(signed.certificate.as_bytes());
    assert_eq!(sent.expect("a certificate"), of_servers);
    assert_eq!(signed.space.as_slice().len(), 3);
    assert_eq!(signed.team_head, team);
    assert_eq!(signed.space_head, Setting::Is(servers.sign(space)));

    // Other heads, or one that is missing.
    let mut later = space;
    later.place.hash = Hash48::from_bytes([9; 48]);
    let mut other = proof.team;
    other.place.hash = Hash48::from_bytes([9; 48]);
    for (team, space) in [
        (team.clone(), None),
        (team, Some(servers.sign(later))),
        (servers.sign(other), Some(servers.sign(space))),
    ] {
        assert_eq!(proof.clone().signed(team, space, &of_servers), None);
    }
    // The key changed between the two heads.
    let next = Servers::new(1);
    let old = (servers.sign(proof.team), Some(next.sign(space)));
    for certificate in [&of_servers, &certificate(&next)] {
        let proof = proof.clone();
        assert_eq!(
            proof.signed(old.0.clone(), old.1.clone(), certificate),
            None
        );
    }
}

/// Carol was a manager, and is a plain member of the team in the meantime. What she made then still counts. A request that has ended, or that never
/// was, has no proof.
#[test]
fn a_request_that_has_ended_has_no_proof() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(CAROL);
    let made = makes_a_request(&mut bed, CAROL);
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    assert_eq!(proof(request(&bed, &INBOX)).entry(), made);
    let nobodys = RequestId::from_bytes([0x73; 16]);
    assert!(is_not_here(&request(&bed, &nobodys)));
    bed.does(ALICE, SpaceOp::RequestEnd { request: INBOX }, Vec::new());
    assert!(is_not_here(&request(&bed, &INBOX)));
}

/// Eleven administrators, each let in by the one before. The way back to the first entry is longer than a message, and nobody gets a part of it.
#[test]
fn a_proof_that_is_too_long_is_none() {
    let mut bed = Bed::new(HistoryMode::Full);
    let mut before = ALICE;
    for n in 20..31 {
        bed.joins_by(before, n);
        let admin = Op::MemberRole {
            member: member(n),
            role: Role::Admin,
            admin_scope: None,
        };
        bed.team_adds(ALICE, &[], admin);
        // Nobody signed that with a passkey, so it counts a day later.
        bed.now += A_DAY;
        before = n;
    }
    bed.team_adds(before, &[], takes_out_the_laptop(DAVE));
    let shown = hears(&bed, who(DAVE), About::Account);
    assert_eq!(shown, Shown::NotHere(NotShown::TooLong));
}

/// A row that cannot be read is never "nobody has signed that": another server can perhaps read it.
#[test]
fn a_row_that_cannot_be_read_is_no_missing_entry() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    makes_a_request(&mut bed, ALICE);
    bed.team_adds(ALICE, &[], takes_out_the_laptop(BOB));
    let (checks, account) = (&checks(bed.teams, &NoMemory), &account());
    let now = at(bed.now);
    let ends = [
        asks(&bed, who(BOB), About::Account),
        asks(&bed, who(CAROL), About::Space(SPACE)),
    ];
    type Asks<'a> = Box<dyn Fn(&dyn RegistryRead) -> Result<Shown, StoreError> + 'a>;
    let mut questions: Vec<Asks<'_>> = Vec::new();
    for whether in &ends {
        questions.push(Box::new(move |rows| of_an_end(rows, checks, whether, now)));
    }
    questions.push(Box::new(move |rows| {
        of_request(rows, checks, account, &SPACE, &INBOX, now)
    }));
    for ask in questions {
        let whole = ask(&bed.reg);
        assert!(matches!(whole, Ok(Shown::Proof(_))), "{whole:?}");
        let mut nth = 1;
        loop {
            let rows = FaultyRead::new(&bed.reg, nth);
            let said = ask(&rows);
            if rows.calls() < nth {
                assert_eq!(said, whole);
                break;
            }
            assert_eq!(said, Err(StoreError::Unavailable), "read {nth}");
            nth += 1;
        }
    }
}
