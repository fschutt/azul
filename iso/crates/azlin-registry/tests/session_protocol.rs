//! A device asks the registry for new credentials, and everything between them goes wrong: answers get lost,
//! questions come late, disks are full, programs ask at the same time. Both sides are the real ones: the
//! device is `azlin-session`, the server is `prepare_refresh` and `apply_refresh` with the issuer that signs
//! credentials. Only the connection is played, so a test can hold a question back.

use std::sync::{Arc, Mutex};

use azlin_creds::{
    certify, verify_credential_bytes, Certificate, CredentialIssuer, FamilyToken, GrantClaims,
    Holder, InstalledAccount, NodeTime, RefreshAnswerWire, RefreshFrom, RefreshRequest, SeedSigner,
    Shown, VerifierNow, VerifyRules,
};
use azlin_keys::UnixTime;
use azlin_regbase::{
    AnchorSet, AnchorsFrom, ClientVersion, DocumentKey, Exporter, KeyEpoch, KeyWindow, MetaGroupId,
    Place, SignerId,
};
use azlin_registry::{
    entries::team_place,
    session::{
        apply_refresh, prepare_refresh, Grant, RefreshOutcome, RefreshRequest as AtTheLeader,
    },
    testkit::{connection, first_entry, keys_with, signing_key, Fixture, SeededEntropy},
    Change, DeviceRow, DeviceState, EntryKey, EntryRow, LogOf, RegistryRead,
};
use azlin_seams::{hash48, RestoreEpoch};
use azlin_session::{
    reach, Answered, Ended, Keep, KeepFault, LocalTime, Me, NotAlone, NotNow, NotTaken, Reach,
    Refused, Said, Saved, Sent, Session, Show, Signs, Stored, Who,
};

/// The moment at which each test begins, by the clock of the servers.
const START: u64 = 1_800_000_000;
/// The clock of the device is four years behind. No test may need it to be right.
const BEHIND: u64 = 4 * 365 * 86_400;
const HOUR: u64 = 3_600;
const CLIENT: ClientVersion = ClientVersion::new(1, 0, 0);

fn here(after: u64) -> LocalTime {
    LocalTime::from_secs(START - BEHIND + after)
}

fn time(after: u64) -> UnixTime {
    UnixTime::from_secs(START + after)
}

// ---- the server ----

struct Server {
    fx: Fixture,
    index: u64,
    random: SeededEntropy,
    signer: SeedSigner,
    certificate: Certificate,
    anchors: AnchorSet,
}

impl Server {
    fn new() -> Server {
        let group = MetaGroupId::FIRST;
        let identity = signing_key(1);
        let anchors = AnchorSet {
            payments: Vec::new(),
            operator: Vec::new(),
            identity: vec![(
                group,
                KeyWindow {
                    public: identity.public().clone(),
                    not_before: UnixTime::from_secs(0),
                    not_after: None,
                    revoked_from: None,
                },
            )],
            from: AnchorsFrom::NoMap,
        };
        let mut random = SeededEntropy::new(41);
        let credential_key = signing_key(2);
        let certificate = certify(
            &SeedSigner::new(identity),
            group,
            KeyEpoch::new(1),
            credential_key.public().clone(),
            UnixTime::from_secs(START - 86_400),
            time(30 * 86_400),
            &mut random,
        )
        .unwrap();
        let mut fx = Fixture::personal();
        let device = fx.device;
        edit(&mut fx, |row| {
            assert_eq!(row.device, device);
            row.keys = keys_with(&device_key());
        });
        Server {
            fx,
            index: 1,
            random,
            signer: SeedSigner::new(credential_key),
            certificate,
            anchors,
        }
    }

    /// Answers what came over the connection with this exporter.
    fn answers(&mut self, asked: &Asked, over: u8, after: u64) -> RefreshAnswerWire {
        let request = AtTheLeader {
            wire: RefreshRequest::decode(&asked.0).unwrap(),
            exporter: connection(over),
            restores: RestoreEpoch::ZERO,
            sso: None,
            attestation: None,
        };
        let prepared = prepare_refresh(&mut self.random, request).unwrap();
        self.index += 1;
        let ctx = self.fx.ctx(self.index, START + after);
        let applied = apply_refresh(&self.fx.reg, &ctx, &prepared.cmd).unwrap();
        self.fx.commit(&applied).unwrap();
        let answer = match applied.reply {
            RefreshOutcome::Refused(why) => {
                use azlin_registry::Refusal as _;
                RefreshAnswerWire::refused(why.word(), why.spent_nothing(), None, None)
            }
            RefreshOutcome::Granted(grant) => {
                let credential = self.credential(&grant);
                let ends = grant.family_expires_at;
                let token = prepared
                    .pending
                    .map(|token| token.into_answer(grant).unwrap().token.into_family_token());
                RefreshAnswerWire::granted(credential, token, ends, Vec::new())
            }
        };
        // It goes over the wire.
        RefreshAnswerWire::decode(&answer.encode().unwrap()).unwrap()
    }

    fn credential(&mut self, grant: &Grant) -> Vec<u8> {
        let facts = &grant.facts;
        let issuer = CredentialIssuer::new(
            &self.signer,
            self.certificate.clone(),
            &self.anchors,
            facts.issued_at,
            &mut self.random,
        )
        .unwrap();
        let claims = GrantClaims {
            account: facts.account,
            member: facts.member,
            device: facts.device,
            family: facts.family,
            policy_epoch: facts.policy_epoch,
            scopes: None,
            issued_at: facts.issued_at,
            expires_at: facts.expires_at,
            nonce: facts.nonce,
            sso: None,
            holder: Holder::Key(facts.holder),
            hardware: facts.hardware,
            place: facts.place,
        };
        let credential = issuer.issue(claims, &mut self.random).unwrap();
        credential.encode().unwrap()
    }

    /// The first token of the device, as it got it on the day on which it was let in.
    fn first_token(&self) -> FamilyToken {
        FamilyToken::new(self.fx.family, self.fx.token.secret.duplicate())
    }

    /// How far this server has read the team log.
    fn stand(&self) -> Said<Place> {
        team_place(&self.fx.reg, &self.fx.account, RestoreEpoch::ZERO)
            .unwrap()
            .into()
    }

    /// Somebody writes the next entry into the team log.
    fn next_entry(&mut self) {
        let Said::This(last) = self.stand() else {
            panic!("the account of the tests has a team log");
        };
        let last = EntryKey {
            log: LogOf::Team,
            seq: last.seq,
        };
        let key = last.next().unwrap();
        self.fx.reg.seed(&[Change::AddEntry(EntryRow {
            key,
            hash: hash48("session-protocol-test", &[&key.seq.get().to_be_bytes()]),
            ..first_entry(self.fx.account)
        })]);
    }
}

fn edit(fx: &mut Fixture, change: impl FnOnce(&mut DeviceRow)) {
    let mut row = fx.reg.device(&fx.device).unwrap().unwrap();
    change(&mut row);
    fx.reg.seed(&[Change::PutDevice(row)]);
}

// ---- the device ----

fn device_key() -> DocumentKey {
    signing_key(3)
}

/// The bytes of a question, as they lie in a network that may hold them back.
#[derive(Clone)]
struct Asked(Vec<u8>);

/// The two kinds of devices: each test that is good for both runs with both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Key,
    Token,
}

struct Device {
    session: Session<Shelf>,
    shelf: Shelf,
    key: DocumentKey,
    random: SeededEntropy,
}

fn me(server: &Server, kind: Kind) -> Me {
    let device = server.fx.device;
    let key: SignerId = device_key().public().id();
    Me {
        account: server.fx.account,
        who: match kind {
            Kind::Key => Who::Device { device, key },
            Kind::Token => Who::WithoutKey { device },
        },
    }
}

impl Device {
    /// A device that has its first credential since `START`.
    fn new(server: &mut Server, kind: Kind) -> Device {
        let me = me(server, kind);
        let shelf = Shelf::default();
        let request = RefreshRequest {
            account: me.account,
            from: RefreshFrom::WithoutKey {
                device: server.fx.device,
                token: server.first_token(),
            },
            client: CLIENT,
        };
        let asked = Asked(request.encode().unwrap().to_vec());
        let answer = server.answers(&asked, 0, 0);
        let (session, answered) = Session::first(me, shelf.clone(), answer, here(0)).unwrap();
        assert!(matches!(answered, Answered::Renewed { .. }));
        Device {
            session,
            shelf,
            key: device_key(),
            random: SeededEntropy::new(43),
        }
    }

    /// Asks over the connection with this exporter.
    fn asks(&mut self, over: u8, after: u64) -> (Asked, Sent<Shelf>) {
        let turn = self.session.begin(here(after)).unwrap();
        let signs = Signs::Key(&self.key);
        let exporter: Exporter = connection(over);
        let random = &mut self.random;
        let made = turn.question(&exporter, CLIENT, signs, random, here(after));
        let (request, sent) = made.unwrap();
        (Asked(request.encode().unwrap().to_vec()), sent)
    }

    /// Asks, and everything goes well.
    fn renews(&mut self, server: &mut Server, after: u64) -> Answered {
        let (asked, sent) = self.asks(1, after);
        let answer = server.answers(&asked, 1, after);
        sent.answered(answer, here(after)).unwrap()
    }

    fn is_signed_in(&mut self, server: &mut Server, after: u64) {
        for more in 0..3 {
            let after = after + more;
            let answered = self.renews(server, after);
            let expected = Answered::Renewed {
                notices: Vec::new(),
                saved: Saved::Yes,
            };
            assert_eq!(answered, expected, "question {more}");
            assert!(matches!(self.session.show(here(after)), Show::This(_)));
        }
    }

    /// When the program may ask again after a loss at `after`.
    fn waits(&self, after: u64) -> u64 {
        match self.session.begin(here(after)).err() {
            None => after,
            Some(NotNow::Until(until)) => until.as_secs() - here(0).as_secs(),
            Some(other) => panic!("{other:?}"),
        }
    }
}

/// The place for the record, in the memory. A clone is the same place.
#[derive(Clone, Default)]
struct Shelf(Arc<Mutex<OnShelf>>);

#[derive(Default)]
struct OnShelf {
    record: Option<Vec<u8>>,
    is_taken: bool,
    is_full: bool,
}

struct Mine(Shelf);

impl Drop for Mine {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().is_taken = false;
    }
}

impl Shelf {
    fn is_full(&self, is_full: bool) {
        self.0.lock().unwrap().is_full = is_full;
    }
}

impl Keep for Shelf {
    type Alone = Mine;

    fn alone(&self) -> Result<Mine, NotAlone> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.is_taken {
            return Err(NotAlone::Taken);
        }
        shelf.is_taken = true;
        Ok(Mine(self.clone()))
    }

    fn read(&self) -> Result<Stored, KeepFault> {
        Ok(match &self.0.lock().unwrap().record {
            None => Stored::Nothing,
            Some(record) => Stored::Record(record.clone().into()),
        })
    }

    fn write(&self, _: &Mine, record: &[u8]) -> Result<(), KeepFault> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.is_full {
            return Err(KeepFault::NotWritten);
        }
        shelf.record = Some(record.to_vec());
        Ok(())
    }
}

// ---- a message gets lost ----

/// The server gives a new credential, and the answer never comes. The device asks again when it may, and
/// goes on as if nothing had been: ten times in a row, and also when the question itself was lost.
#[test]
fn a_lost_answer_to_a_refresh_locks_nobody_out() {
    for kind in [Kind::Key, Kind::Token] {
        let mut server = Server::new();
        let mut device = Device::new(&mut server, kind);
        let mut after = 10;
        for round in 0..10 {
            let (asked, sent) = device.asks(1, after);
            if round % 3 != 2 {
                let _ = server.answers(&asked, 1, after);
            }
            after += 30;
            let _ = sent.lost(here(after));
            after = device.waits(after);
        }
        device.is_signed_in(&mut server, after);
    }
}

/// What the wait is for. The server gets the first question late, after the second one. A device that asks
/// again at once has the token of the second answer then, and the server has given that one up for the late
/// question: the next refresh looks like a thief. This device does not ask before the late question is done.
#[test]
fn a_question_that_comes_late_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Token);
    let (late, sent) = device.asks(1, 10);
    let _ = sent.lost(here(40));
    let again = device.waits(40);
    assert_eq!(
        again, 100,
        "a server works 20 seconds on a question, at most"
    );
    let _ = server.answers(&late, 1, 59);
    device.is_signed_in(&mut server, again);

    // The same without the wait, to see that it does something.
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Token);
    let (late, sent) = device.asks(1, 10);
    drop(sent.nothing_done());
    device.renews(&mut server, 40);
    let _ = server.answers(&late, 1, 59);
    assert_eq!(
        device.renews(&mut server, 60),
        Answered::Refused(Refused::SignInAgain(Ended::TokenUsedTwice))
    );
}

/// With a key there is nothing to wait for: the late question of before takes nothing from the device.
#[test]
fn a_device_with_a_key_does_not_wait_for_a_late_question() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Key);
    let (late, sent) = device.asks(1, 10);
    let _ = sent.lost(here(40));
    assert_eq!(device.waits(40), 40);
    device.renews(&mut server, 40);
    let _ = server.answers(&late, 1, 59);
    device.is_signed_in(&mut server, 60);
}

/// The program ends with a question on its way, and somebody starts it again at once.
#[test]
fn a_program_that_was_killed_goes_on_with_the_session() {
    for kind in [Kind::Key, Kind::Token] {
        let mut server = Server::new();
        let mut device = Device::new(&mut server, kind);
        let (asked, sent) = device.asks(1, 10);
        drop(sent);
        let _ = server.answers(&asked, 1, 11);
        device.session = Session::open(me(&server, kind), device.shelf.clone()).unwrap();
        let again = device.waits(12);
        device.is_signed_in(&mut server, again);
    }
}

// ---- the device cannot write, or is not alone ----

/// The new token does not fit on the disk. The device goes on with the old one, which the server takes for
/// the repeat of a lost answer.
#[test]
fn a_full_disk_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Token);
    let (asked, sent) = device.asks(1, 10);
    let answer = server.answers(&asked, 1, 10);
    device.shelf.is_full(true);
    let said = sent.answered(answer, here(11));
    assert_eq!(said, Err(NotTaken::NotKept(KeepFault::NotWritten)));
    device.shelf.is_full(false);
    let again = device.waits(11);
    device.is_signed_in(&mut server, again);
}

/// The window and the command line of one program take turns. Neither of them ever shows a token that the
/// other one has spent.
#[test]
fn two_programs_of_one_device_take_turns() {
    for kind in [Kind::Key, Kind::Token] {
        let mut server = Server::new();
        let mut window = Device::new(&mut server, kind);
        let mut line = Device {
            session: Session::open(me(&server, kind), window.shelf.clone()).unwrap(),
            shelf: window.shelf.clone(),
            key: device_key(),
            random: SeededEntropy::new(47),
        };
        for round in 0..4 {
            let after = 100 * (round + 1);
            for one in [&mut window, &mut line] {
                // The first look says that the other one was here.
                match one.session.begin(here(after)).err() {
                    None => assert_eq!(round, 0, "{kind:?}: the window asks first"),
                    Some(said) => assert_eq!(said, NotNow::Renewed, "{kind:?}"),
                }
                assert!(matches!(
                    one.renews(&mut server, after),
                    Answered::Renewed { .. }
                ));
            }
        }
    }
}

// ---- who may not come in stays out ----

/// The care above does not switch the alarm off. Somebody has a copy of a token from last week and shows it:
/// the family ends for him and for the device, and the device says so to its person.
#[test]
fn a_thief_with_an_old_token_is_still_found() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Token);
    let (stolen, sent) = device.asks(1, 10);
    let answer = server.answers(&stolen, 1, 10);
    let _ = sent.answered(answer, here(10)).unwrap();
    device.renews(&mut server, 20);

    let answer = server.answers(&stolen, 9, HOUR);
    assert!(answer.credential.is_none(), "the thief gets nothing");
    assert_eq!(
        device.renews(&mut server, HOUR + 1),
        Answered::Refused(Refused::SignInAgain(Ended::TakenOut))
    );
}

/// A server in between hands on what the device has signed for the connection to it.
#[test]
fn the_question_of_one_connection_is_refused_on_another() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Key);
    let (asked, sent) = device.asks(1, 10);
    let answer = server.answers(&asked, 2, 10);
    assert!(answer.credential.is_none());
    assert_eq!(
        sent.answered(answer, here(10)).unwrap(),
        Answered::Refused(Refused::SignInAgain(Ended::NotKnown))
    );
    device.is_signed_in(&mut server, 11);
}

/// A device that was taken out gets no new credential. It keeps what it has, because the word of one server
/// deletes nothing.
#[test]
fn a_device_that_was_taken_out_gets_nothing_new_and_loses_nothing() {
    // The registry does not know the key of such a device any more. The family of the token is still there.
    for (kind, ended) in [(Kind::Key, Ended::NotKnown), (Kind::Token, Ended::TakenOut)] {
        let mut server = Server::new();
        let mut device = Device::new(&mut server, kind);
        edit(&mut server.fx, |row| row.state = DeviceState::Revoked);
        assert_eq!(
            device.renews(&mut server, 10),
            Answered::Refused(Refused::SignInAgain(ended)),
            "{kind:?}"
        );
        assert!(matches!(device.session.show(here(11)), Show::This(_)));
        assert!(Session::open(me(&server, kind), device.shelf.clone()).is_ok());
    }
}

// ---- the credential is good for something ----

/// The credential that the device shows and the proof that it makes open the connection they were made for,
/// and no other one.
#[test]
fn the_new_credential_opens_the_connection_that_it_is_shown_on() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server, Kind::Key);
    device.renews(&mut server, HOUR);
    let Show::This(credential) = device.session.show(here(HOUR)) else {
        panic!("it has just got a new one");
    };
    let signs = Signs::Key(&device.key);
    let hello = device
        .session
        .me()
        .hello(&connection(5), signs, &mut device.random)
        .unwrap();
    let opens = |over: u8| {
        let shown = Shown {
            exporter: &connection(over),
            proof: Some(&hello),
        };
        let groups = InstalledAccount::new(server.fx.account, MetaGroupId::FIRST);
        let now = VerifierNow::trusted(NodeTime::from_secs(START + HOUR + 5));
        let rules = VerifyRules::default();
        verify_credential_bytes(&credential, &shown, &server.anchors, &groups, now, &rules)
    };
    assert_eq!(opens(5).unwrap().device(), Some(server.fx.device));
    assert!(opens(6).is_err());
}

/// Bob is taken out with the next entry of the team log. A server without a connection to the others does
/// not know it, and Anna's laptop, which got its credential after that, asks another one.
#[test]
fn a_server_that_was_cut_off_is_found_out() {
    let mut server = Server::new();
    let cut_off = server.stand();
    let mut device = Device::new(&mut server, Kind::Key);
    assert_eq!(device.session.place(), cut_off);
    server.next_entry();
    device.renews(&mut server, HOUR);
    let Said::This(known) = device.session.place() else {
        panic!("it has a credential");
    };
    assert_eq!(reach(&server.stand(), &known), Reach::FarEnough);
    assert_eq!(reach(&cut_off, &known), Reach::Behind);
}
