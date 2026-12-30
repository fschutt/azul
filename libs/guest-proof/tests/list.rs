//! A guest reads the member list of a folder. He has no team log of the company, only what the storage proves to him.

mod common;

use std::collections::BTreeSet;

use azlin_guest_proof::testkit::{device, group, member, Company, Servers, A_WEEK};
use azlin_known::Read;
use azlin_regbase::{
    document_verifier, PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature, Place,
};
use azlin_seams::{
    sim::Rng, ChainSeq, Entropy, EntropyError, Epoch, Hash48, KeyId, RestoreEpoch, SpaceId, Stamp,
};
use azlin_space_log::{Members, Position, UpTo};
use azlin_spaces::{
    settle_by_proofs, take_by_proofs, write_entry, ByProofs, EntryText, Fits, GrantRole, GrantTo,
    Grantee, HeadsOf, HistoryMode, NotTaken, OtherTeam, Payer, RekeyReason, SpaceEntry, SpaceKind,
    SpaceOp, SpaceRefusal, SpaceState, Stood, ToAsk, Writers, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{Role, TeamState};
use azlin_wire::verbs::WhoIs;
use common::{guest, may, who, whose, Phone};

const HOUR: u64 = 3600;
const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);

/// Bytes that are the same in each run.
struct Dice(Rng);

impl Entropy for Dice {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

/// Whether a passkey lies beside an order.
#[derive(Clone, Copy)]
enum Passkey {
    Beside,
    None,
}

/// The member list as the servers keep it: each entry with the time at which it came.
struct List {
    entries: Vec<(SpaceEntry, Stamp)>,
}

impl List {
    /// Member `by` makes a folder.
    fn of(ours: &Company, by: u8) -> List {
        let mut list = List {
            entries: Vec::new(),
        };
        let create = SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: member(by),
            key_id: KeyId::from_bytes([1; 32]),
        };
        list.adds(ours, by, Passkey::None, create);
        list
    }

    /// The device `by` signs the next entry. It has read the whole team log.
    fn adds(&mut self, ours: &Company, by: u8, passkey: Passkey, op: SpaceOp) {
        self.names(ours, by, ours.place(), passkey, op);
    }

    /// The same for a device that names this place of the team log.
    fn names(&mut self, ours: &Company, by: u8, team: Place, passkey: Passkey, op: SpaceOp) {
        let text = self.text(by, team, op);
        self.entries
            .push((signed(ours, by, text, passkey), ours.now()));
    }

    /// The newest place of this list and of the team log.
    fn place(&self, ours: &Company) -> Position {
        let (last, _) = self.entries.last().expect("a first entry");
        Position {
            space_chain: Place {
                seq: last.text.seq,
                hash: last.hash,
                restores: last.text.epoch,
            },
            team_log: ours.place(),
        }
    }

    fn text(&self, by: u8, team: Place, op: SpaceOp) -> EntryText {
        let (seq, prev) = match self.entries.last() {
            Some((last, _)) => (last.text.seq.next().expect("a short list"), last.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        EntryText {
            space: SPACE,
            seq,
            prev,
            epoch: RestoreEpoch::new(0),
            signer: device(by),
            team,
            op,
        }
    }
}

fn signed(company: &Company, by: u8, text: EntryText, passkey: Passkey) -> SpaceEntry {
    let written = write_entry(&text).expect("a short entry");
    let mut dice = Dice(Rng::new(text.seq.get()));
    let key = company.key(&device(by));
    let set = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut dice);
    let set = set.expect("a signature").as_bytes().to_vec();
    let passkeys = match passkey {
        Passkey::Beside => vec![a_passkey()],
        Passkey::None => Vec::new(),
    };
    text.signed(set, Vec::new(), passkeys)
        .expect("a short entry")
}

fn a_passkey() -> PasskeyProof {
    let document = || PasskeyDocument::new(vec![2; 8]).expect("8 bytes");
    PasskeyProof {
        passkey: PasskeyId::new(vec![1; 8]).expect("8 bytes"),
        client_data: document(),
        authenticator_data: document(),
        signature: PasskeySignature::new(vec![3; 8]).expect("8 bytes"),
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

fn to_member(n: u8, role: GrantRole) -> SpaceOp {
    gives(GrantTo::Member(member(n)), role)
}

fn to_group(n: u8, role: GrantRole) -> SpaceOp {
    gives(GrantTo::Group(group(n)), role)
}

fn to_guest(company: &Company, n: u8, role: GrantRole) -> SpaceOp {
    let guest = GrantTo::Guest {
        account: company.account(),
        member: member(n),
        first_entry: company.first_entry(),
        log: company.place(),
    };
    gives(guest, role)
}

fn as_guest(company: &Company, n: u8) -> Grantee {
    Grantee::External {
        account: company.account(),
        member: member(n),
    }
}

/// The next key, as the device of a manager makes one after somebody has lost a right.
fn next_key() -> SpaceOp {
    SpaceOp::Rekey {
        epoch: Epoch::new(2).expect("a second key"),
        key_id: KeyId::from_bytes([2; 32]),
        reason: RekeyReason::Removal,
        after: UpTo::Nothing,
        ends: None,
        guests: None,
    }
}

/// A guest with her copy of the list. She asks the storage whenever something is missing.
struct Guest<'a> {
    phone: Phone<'a>,
    /// The log of her own company, when she has one with more people.
    own: Option<&'a TeamState>,
    /// The company of another guest, and what she knows of it.
    third: Option<(&'a Company, Phone<'a>)>,
    list: SpaceState,
    read: usize,
    asked: BTreeSet<ToAsk>,
}

impl<'a> Guest<'a> {
    fn of(servers: &'a Servers, ours: &Company) -> Guest<'a> {
        Guest {
            phone: Phone::of(servers, ours),
            own: None,
            third: None,
            list: SpaceState::new(SPACE, ours.account()),
            read: 0,
            asked: BTreeSet::new(),
        }
    }

    /// Reads every entry that she has not read yet.
    fn reads(&mut self, list: &List, ours: &Company) -> Result<(), NotTaken> {
        for (entry, at) in &list.entries[self.read..] {
            self.answered(ours, |list, known| {
                take_by_proofs(list, entry, *at, known, &document_verifier())
            })?;
            self.read += 1;
        }
        Ok(())
    }

    /// Ends the waits that are over now. Both heads are new ones.
    fn settles(&mut self, ours: &Company) -> Result<(), NotTaken> {
        let now = ours.now();
        self.settles_up_to(
            ours,
            HeadsOf {
                list: now,
                team: now,
            },
        )
    }

    fn settles_up_to(&mut self, ours: &Company, heads: HeadsOf) -> Result<(), NotTaken> {
        self.answered(ours, |list, known| settle_by_proofs(list, heads, known))
    }

    fn answered(
        &mut self,
        ours: &Company,
        mut does: impl FnMut(&mut SpaceState, &ByProofs<'_>) -> Result<(), NotTaken>,
    ) -> Result<(), NotTaken> {
        for _ in 0..5 {
            let mut others: Vec<&dyn OtherTeam> = vec![&self.phone.knows];
            if let Some((_, phone)) = &self.third {
                others.push(&phone.knows);
            }
            let known = ByProofs {
                logs: self.own.as_slice(),
                others: &others,
                restores: &self.phone.restores,
                now: ours.now(),
            };
            let before = self.list.state_hash();
            let why = match does(&mut self.list, &known) {
                Err(NotTaken::Ask(questions)) => questions,
                done => return done,
            };
            assert_eq!(
                self.list.state_hash(),
                before,
                "an entry that is not taken changes nothing"
            );
            for question in why {
                let who = match question {
                    ToAsk::Device { device, .. } => WhoIs::Device { device },
                    ToAsk::Member { member, .. } => WhoIs::Member { member },
                    ToAsk::InGroup { member, group, .. } => WhoIs::InGroup { member, group },
                    ToAsk::HowFar { .. } => common::who(1),
                };
                let third = self.third.as_mut();
                let (company, phone) =
                    match third.filter(|(of, _)| of.account() == question.account()) {
                        Some((company, phone)) => (*company, phone),
                        None => (ours, &mut self.phone),
                    };
                phone.asks(company, &who).expect("a right answer");
                self.asked.insert(question);
            }
        }
        panic!("the same questions again and again");
    }

    fn role(&self, of: Grantee) -> Option<GrantRole> {
        let grant = self.list.grant(&of)?;
        grant.is_active().then_some(grant.role)
    }

    fn role_of(&self, n: u8) -> Option<GrantRole> {
        self.role(Grantee::Member(member(n)))
    }
}

/// Anna shares a folder with Bob, with a group and with Carol. Carol has an account of her own. She reads the list and
/// knows afterwards who may write there. For that she had to ask about one device.
#[test]
fn a_guest_reads_the_member_list() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.makes_group(2, None);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::None, to_member(5, GrantRole::Editor));
    list.adds(&ours, 1, Passkey::None, to_group(2, GrantRole::Viewer));
    let editor = GrantRole::Editor;
    list.adds(&ours, 1, Passkey::Beside, to_guest(&theirs, 3, editor));

    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role_of(5), Some(GrantRole::Editor));
    let of_the_group = carol.role(Grantee::Group(group(2)));
    assert_eq!(of_the_group, Some(GrantRole::Viewer));
    let carols = as_guest(&theirs, 3);
    assert_eq!(carol.role(carols), Some(GrantRole::Editor));
    let annas_device = ToAsk::Device {
        account: ours.account(),
        device: device(1),
    };
    assert_eq!(carol.asked, BTreeSet::from([annas_device]));

    // She leaves. The entry is signed by her own device, and that stands in the log that she has.
    let leaves = SpaceOp::Revoke { grantee: carols };
    let text = list.text(3, ours.place(), leaves);
    let entry = signed(&theirs, 3, text, Passkey::None);
    list.entries.push((entry, ours.now().max(theirs.now())));
    carol.own = Some(theirs.state());
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role(carols), None);
}

/// Dave managed the folder and was let go. He has his old laptop, and somebody helps him who has the servers. He names a
/// place of the team log at which he was still there, and makes Mallory a manager.
#[test]
fn a_manager_who_was_taken_out_signs_with_no_old_place() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    for n in [4, 5, 6] {
        ours.lets_in(1, n, Role::Member, &[]);
    }
    let mut list = List::of(&ours, 4);
    list.adds(&ours, 4, Passkey::None, to_member(5, GrantRole::Editor));
    let then = ours.place();
    let mut early = Guest::of(&servers, &ours);
    assert_eq!(early.reads(&list, &ours), Ok(()));
    ours.takes_out(4);

    // What he signed before that counts, also for somebody who reads the list for the first time.
    let mut late = Guest::of(&servers, &ours);
    assert_eq!(late.reads(&list, &ours), Ok(()));
    assert_eq!(late.role_of(5), Some(GrantRole::Editor));

    let mallory = to_member(6, GrantRole::Manager);
    list.names(&ours, 4, then, Passkey::Beside, mallory);
    for guest in [&mut early, &mut late] {
        let refused = guest.reads(&list, &ours);
        let expected = SpaceRefusal::SignerNotActive;
        assert_eq!(refused, Err(NotTaken::Refused(expected)));
        assert_eq!(guest.role_of(6), None);
    }
}

/// Nobody who may not manage the folder writes into its list, and nobody signs for somebody else.
#[test]
fn an_entry_without_a_right_is_refused() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let start = |ours: &Company| {
        let mut list = List::of(ours, 1);
        list.adds(ours, 1, Passkey::None, to_member(5, GrantRole::Editor));
        list
    };
    let refused = |list: &List| {
        let mut carol = Guest::of(&servers, &ours);
        carol.reads(list, &ours).expect_err("it counts")
    };

    let mut by_an_editor = start(&ours);
    let grant = to_member(6, GrantRole::Editor);
    by_an_editor.adds(&ours, 5, Passkey::Beside, grant.clone());
    let why = refused(&by_an_editor);
    assert!(
        matches!(why, NotTaken::Refused(SpaceRefusal::NotAManager { .. })),
        "{why:?}"
    );

    let mut with_another_key = start(&ours);
    let text = with_another_key.text(1, ours.place(), grant.clone());
    let entry = signed(&ours, 5, text, Passkey::None);
    with_another_key.entries.push((entry, ours.now()));
    let why = refused(&with_another_key);
    assert_eq!(why, NotTaken::Refused(SpaceRefusal::BadSignature));

    // A device that is in no company.
    let mut by_a_stranger = start(&ours);
    by_a_stranger.adds(&ours, 99, Passkey::None, grant.clone());
    let why = refused(&by_a_stranger);
    assert_eq!(why, NotTaken::Refused(SpaceRefusal::SignerUnknown));

    // A place of the team log that has another entry.
    let mut with_another_log = start(&ours);
    let invented = Place {
        seq: ChainSeq::MIN,
        hash: Hash48::from_bytes([9; 48]),
        restores: RestoreEpoch::new(0),
    };
    with_another_log.names(&ours, 1, invented, Passkey::None, grant);
    let why = refused(&with_another_log);
    let expected = SpaceRefusal::AnotherTeamLog { named: invented };
    assert_eq!(why, NotTaken::Refused(expected));
}

/// Without a passkey an order that makes a manager waits a day. With one it counts at once.
#[test]
fn an_order_without_a_passkey_waits_a_day() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::Beside, to_member(5, GrantRole::Manager));
    list.adds(&ours, 1, Passkey::None, to_member(6, GrantRole::Manager));
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role_of(5), Some(GrantRole::Manager));
    for hours in [0, 23] {
        ours.waits(hours * HOUR);
        assert_eq!(carol.settles(&ours), Ok(()));
        assert_eq!(carol.role_of(6), None);
    }
    ours.waits(2 * HOUR);
    assert_eq!(carol.settles(&ours), Ok(()));
    assert_eq!(carol.role_of(6), Some(GrantRole::Manager));
}

/// A program on Anna's laptop makes Mallory a manager. In the evening the laptop is taken out. A day later the order
/// would count, and it does not, although nobody has written a word into the member list.
#[test]
fn an_order_of_a_laptop_that_was_taken_out_never_counts() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 6, Role::Member, &[]);
    ours.gets_a_device(1, 11);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 11, Passkey::None, to_member(6, GrantRole::Manager));
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));

    ours.waits(HOUR);
    ours.takes_out_device(1, 11);
    ours.waits(25 * HOUR);
    let mut dora = Guest::of(&servers, &ours);
    assert_eq!(dora.reads(&list, &ours), Ok(()));
    for guest in [&mut carol, &mut dora] {
        assert_eq!(guest.settles(&ours), Ok(()));
        assert_eq!(guest.role_of(6), None);
        assert_eq!(guest.list.waiting().count(), 0);
    }
}

/// Bob leaves the company while an order waits that makes him a manager.
#[test]
fn who_left_while_his_order_waited_gets_no_right() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 5, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::None, to_member(5, GrantRole::Manager));
    ours.takes_out(5);
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.settles(&ours), Ok(()));
    assert_eq!(carol.role_of(5), None);
}

/// The group "leads" manages the folder. Bob is in it and Eve is not. Carol asks about both. Of Eve the storage can only
/// say that no row puts her there, so that is "not known" and no alarm.
#[test]
fn a_group_is_asked_about_and_never_guessed() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[2]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::Beside, to_group(2, GrantRole::Manager));
    list.adds(&ours, 5, Passkey::None, to_member(6, GrantRole::Editor));
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    let bob_in_leads = ToAsk::InGroup {
        account: ours.account(),
        member: member(5),
        group: group(2),
    };
    assert!(carol.asked.contains(&bob_in_leads));

    list.adds(&ours, 6, Passkey::None, to_member(5, GrantRole::Editor));
    assert_eq!(carol.reads(&list, &ours), Err(NotTaken::NotShown));
}

/// Bob managed the folder through "leads", and his order counted after its day. A year later he leaves the group. Dora
/// is let in after that and reads the list from the first entry on: for her the order counts too.
#[test]
fn an_order_counts_although_its_author_left_the_group_later() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[2]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::Beside, to_group(2, GrantRole::Manager));
    list.adds(&ours, 5, Passkey::None, to_member(6, GrantRole::Manager));
    ours.waits(52 * A_WEEK);
    ours.puts(5, 2, false);
    list.adds(&ours, 1, Passkey::None, next_key());
    let mut dora = Guest::of(&servers, &ours);
    assert_eq!(dora.reads(&list, &ours), Ok(()));
    assert_eq!(dora.role_of(6), Some(GrantRole::Manager));
}

/// Dave was the only manager and has left the company. An administrator gives the folder a new one. As long as Dave is
/// there he may not.
#[test]
fn an_administrator_takes_over_only_a_folder_without_a_manager() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 4, Role::Member, &[]);
    ours.lets_in(1, 5, Role::Member, &[]);
    let takes_over = |ours: &Company, mut list: List| {
        list.adds(ours, 1, Passkey::Beside, to_member(5, GrantRole::Manager));
        let mut carol = Guest::of(&servers, ours);
        let read = carol.reads(&list, ours);
        (read, carol.role_of(5))
    };
    let (read, role) = takes_over(&ours, List::of(&ours, 4));
    assert!(
        matches!(
            read,
            Err(NotTaken::Refused(SpaceRefusal::NotAManager { .. }))
        ),
        "{read:?}"
    );
    assert_eq!(role, None);

    let list = List::of(&ours, 4);
    ours.takes_out(4);
    let (read, role) = takes_over(&ours, list);
    assert_eq!(read, Ok(()));
    assert_eq!(role, Some(GrantRole::Manager));
}

/// The answers by time say when somebody left, and a time after the newest answer is not known.
#[test]
fn a_proof_says_when_somebody_left() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 5, Role::Member, &[]);
    let mut carol = Phone::of(&servers, &ours);
    carol.asks(&ours, &whose(5)).expect("a right answer");
    let seconds = |of: Stamp, more: i64| {
        Stamp::from_secs(of.as_secs().checked_add_signed(more).expect("a time"))
    };
    let asks = |phone: &Phone<'_>, time| phone.knows.at_time(&device(5), &member(5), time);
    let there = Read::Known(Stood::Is(ours.signer(&device(5))));
    assert_eq!(asks(&carol, ours.now()), there);
    let later = asks(&carol, seconds(ours.now(), 1));
    assert!(matches!(later, Read::NotKnown(_)), "{later:?}");

    ours.takes_out(5);
    carol.asks(&ours, &who(5)).expect("a right answer");
    let out = ours.settled().member_row(&member(5)).expect("a row").out_at;
    let out = out.expect("the time at which he left");
    // One second does not say which of the two came first.
    assert_eq!(asks(&carol, out), there);
    let gone = Read::Known(Stood::Out { since: out });
    assert_eq!(asks(&carol, seconds(out, 1)), gone);
    assert_eq!(asks(&carol, seconds(ours.now(), 100)), gone);
}

/// A place is compared where the entry is known, and one behind the newest head was not read yet.
#[test]
fn a_named_place_fits_or_not() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    let mut carol = Phone::of(&servers, &ours);
    let first = ours.place();
    assert_eq!(carol.knows.fits(&first), Fits::NotReadYet);
    carol.asks(&ours, &whose(1)).expect("a right answer");
    assert_eq!(carol.knows.fits(&first), Fits::Same);
    ours.lets_in(1, 5, Role::Member, &[]);
    assert_eq!(carol.knows.fits(&ours.place()), Fits::NotReadYet);
    carol.asks(&ours, &whose(5)).expect("a right answer");
    for place in [first, ours.place()] {
        assert_eq!(carol.knows.fits(&place), Fits::Same);
        let invented = Place {
            hash: Hash48::from_bytes([9; 48]),
            ..place
        };
        assert_eq!(carol.knows.fits(&invented), Fits::OtherHash);
    }
}

/// The group "leads" becomes a manager without a passkey, so that waits a day. The next entry is of Bob, who is in the
/// group. When it comes, the day is over, and his right is a day old and not a year.
#[test]
fn a_right_that_waited_counts_for_the_next_entry() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[2]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::None, to_group(2, GrantRole::Manager));
    let mut too_early = List {
        entries: list.entries.clone(),
    };
    ours.waits(HOUR);
    too_early.adds(&ours, 5, Passkey::None, to_member(6, GrantRole::Editor));
    let mut carol = Guest::of(&servers, &ours);
    let refused = carol.reads(&too_early, &ours);
    assert!(
        matches!(
            refused,
            Err(NotTaken::Refused(SpaceRefusal::NotAManager { .. }))
        ),
        "{refused:?}"
    );

    ours.waits(24 * HOUR);
    list.adds(&ours, 5, Passkey::None, to_member(6, GrantRole::Editor));
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role_of(6), Some(GrantRole::Editor));
    let leads = carol.role(Grantee::Group(group(2)));
    assert_eq!(leads, Some(GrantRole::Manager));
}

/// Eve has managed the folder in her own name for an hour, and through "leads" since its first day. So she may take out
/// Bob, who came later than the group. Fred is not in the group, and has had his own right for an hour too.
#[test]
fn an_old_right_through_a_group_is_asked_about() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[2]);
    ours.lets_in(1, 7, Role::Member, &[]);
    let manager = GrantRole::Manager;
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::Beside, to_group(2, manager));
    ours.waits(A_WEEK);
    list.adds(&ours, 1, Passkey::Beside, to_member(5, manager));
    ours.waits(2 * A_WEEK);
    list.adds(&ours, 1, Passkey::Beside, to_member(6, manager));
    list.adds(&ours, 1, Passkey::Beside, to_member(7, manager));
    ours.waits(HOUR);
    let bob_out = || SpaceOp::Revoke {
        grantee: Grantee::Member(member(5)),
    };

    let mut of_fred = List {
        entries: list.entries.clone(),
    };
    of_fred.adds(&ours, 7, Passkey::Beside, bob_out());
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&of_fred, &ours), Err(NotTaken::NotShown));
    assert_eq!(carol.role_of(5), Some(manager));

    list.adds(&ours, 6, Passkey::Beside, bob_out());
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role_of(5), None);
}

/// Carol is an editor. An order that makes her a manager waits a day, and in the evening she leaves her company. Two days
/// later Anna takes her out of the folder. What Carol wrote as an editor counts, and with the entry that takes her out she
/// is no editor again.
#[test]
fn whoever_left_and_was_taken_out_has_no_older_right() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let of_her_log = theirs.place().seq;
    let editor = to_guest(&theirs, 3, GrantRole::Editor);
    let manager = to_guest(&theirs, 3, GrantRole::Manager);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::Beside, editor);
    list.adds(&ours, 1, Passkey::None, manager);
    let before = list.place(&ours);
    for company in [&mut ours, &mut theirs] {
        company.waits(HOUR);
    }
    theirs.takes_out(3);
    for company in [&mut ours, &mut theirs] {
        company.waits(48 * HOUR);
    }
    let out = SpaceOp::Revoke {
        grantee: as_guest(&theirs, 3),
    };
    list.adds(&ours, 1, Passkey::Beside, out);
    let after = list.place(&ours);

    let mut dora = Guest::of(&servers, &ours);
    assert_eq!(dora.reads(&list, &ours), Ok(()));
    let mut of_carol = Phone::of(&servers, &theirs);
    of_carol.asks(&theirs, &whose(3)).expect("a right answer");
    let others: [&dyn OtherTeam; 2] = [&dora.phone.knows, &of_carol.knows];
    let restores = &dora.phone.restores;
    let now = ours.now().max(theirs.now());
    let lists = Writers::new(&dora.list, &[], restores, now).with_others(&others, restores);
    let carol = guest(&theirs, 3, of_her_log);
    assert!(may(&lists.writer(&carol, &before), &carol));
    assert!(!may(&lists.writer(&carol, &after), &carol));
}

/// A device draws its number itself. Eve is a guest from Carol's company, and her phone has the same number as Anna's second
/// laptop.
#[test]
fn the_key_decides_when_two_devices_have_one_number() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.gets_a_device(1, 7);
    let mut theirs = Company::new(2);
    let mut list = List::of(&ours, 1);
    for n in [3, 7] {
        theirs.lets_in(1, n, Role::Member, &[]);
        let editor = to_guest(&theirs, n, GrantRole::Editor);
        list.adds(&ours, 7, Passkey::Beside, editor);
    }
    let mut carol = Guest::of(&servers, &ours);
    carol.own = Some(theirs.state());
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    let eve = as_guest(&theirs, 7);
    assert_eq!(carol.role(eve), Some(GrantRole::Editor));

    let text = list.text(7, ours.place(), SpaceOp::Revoke { grantee: eve });
    let entry = signed(&theirs, 7, text, Passkey::None);
    list.entries.push((entry, ours.now().max(theirs.now())));
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role(eve), None);

    // An order that waits is looked up in the company of the folder alone.
    let manager = to_guest(&theirs, 3, GrantRole::Manager);
    ours.waits(HOUR);
    list.adds(&ours, 7, Passkey::None, manager);
    ours.waits(25 * HOUR);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.settles(&ours), Ok(()));
    let of_carol = carol.role(as_guest(&theirs, 3));
    assert_eq!(of_carol, Some(GrantRole::Manager));
}

/// Eve gave her laptop the number of Anna's second one on purpose. Carol is a guest from another company and has asked nobody about
/// Eve's yet. When Eve leaves the folder, Carol asks, and goes on reading.
#[test]
fn nobody_is_shut_out_by_a_device_with_the_number_of_another_one() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.gets_a_device(1, 7);
    let mut of_eve = Company::new(2);
    of_eve.lets_in(1, 7, Role::Member, &[]);
    let mut list = List::of(&ours, 1);
    let viewer = to_guest(&of_eve, 7, GrantRole::Viewer);
    list.adds(&ours, 1, Passkey::Beside, viewer);
    let eve = as_guest(&of_eve, 7);
    let text = list.text(7, ours.place(), SpaceOp::Revoke { grantee: eve });
    let entry = signed(&of_eve, 7, text, Passkey::None);
    list.entries.push((entry, ours.now().max(of_eve.now())));

    let mut carol = Guest::of(&servers, &ours);
    carol.third = Some((&of_eve, Phone::of(&servers, &of_eve)));
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    assert_eq!(carol.role(eve), None);
    let laptop = |company: &Company, n| ToAsk::Device {
        account: company.account(),
        device: device(n),
    };
    let asked = [laptop(&ours, 1), laptop(&ours, 7), laptop(&of_eve, 7)];
    assert_eq!(carol.asked, BTreeSet::from(asked));

    // An entry that neither of the two has signed is refused once both have answered.
    let text = list.text(7, ours.place(), to_member(1, GrantRole::Viewer));
    let entry = signed(&Company::new(3), 7, text, Passkey::None);
    list.entries.push((entry, ours.now()));
    let refused = carol.reads(&list, &ours);
    assert_eq!(refused, Err(NotTaken::Refused(SpaceRefusal::BadSignature)));
}

/// Dave has left, and beside him only "leads" managed the folder. Anna owns the company and gives the folder a new manager.
/// Her servers take that only when the group is gone, and no row says that to a guest. So it is no alarm.
#[test]
fn a_group_that_can_be_gone_is_no_alarm() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 4, Role::Member, &[]);
    ours.lets_in(1, 5, Role::Member, &[]);
    let mut list = List::of(&ours, 4);
    list.adds(&ours, 4, Passkey::Beside, to_group(2, GrantRole::Manager));
    ours.takes_out(4);
    list.adds(&ours, 1, Passkey::Beside, to_member(5, GrantRole::Manager));
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Err(NotTaken::NotShown));
    assert_eq!(carol.role_of(5), None);
}

/// A list ends before the head that covers it. A wait ends only when both heads are newer than its end: after the older
/// one somebody can have stopped the order.
#[test]
fn a_list_goes_as_far_as_its_heads() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.waits(HOUR);
    let mut list = List::of(&ours, 1);
    list.adds(&ours, 1, Passkey::None, to_member(5, GrantRole::Manager));
    let entry = ours.now();
    let mut carol = Guest::of(&servers, &ours);
    assert_eq!(carol.reads(&list, &ours), Ok(()));
    let head = Stamp::from_secs(entry.as_secs() - 1);
    let heads = HeadsOf {
        list: head,
        team: entry,
    };
    let after = SpaceRefusal::AfterHead { entry, head };
    let refused = carol.settles_up_to(&ours, heads);
    assert_eq!(refused, Err(NotTaken::Refused(after)));

    ours.waits(25 * HOUR);
    let now = ours.now();
    for heads in [
        HeadsOf {
            list: entry,
            team: now,
        },
        HeadsOf {
            list: now,
            team: entry,
        },
    ] {
        assert_eq!(carol.settles_up_to(&ours, heads), Ok(()));
        assert_eq!(carol.role_of(5), None);
    }
    assert_eq!(carol.settles(&ours), Ok(()));
    assert_eq!(carol.role_of(5), Some(GrantRole::Manager));
}
