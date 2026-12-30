//! A device asks the registry for new credentials, and everything between them goes wrong: answers get lost,
//! questions come late, disks are full, programs ask at the same time, somebody has copied the key. Both sides are
//! the real ones: the device is `azlin-session`, the server is `prepare_refresh` and `apply_refresh` with the issuer
//! that signs credentials. Only the connection is played, so a test can hold a question back.

use std::sync::{Arc, Mutex};

use azlin_creds::{
    certify, verify_credential_bytes, verify_given_out, Certificate, Credential, CredentialIssuer,
    GrantClaims, Holder, InstalledAccount, NodeTime, RefreshAnswerWire, RefreshRequest, SeedSigner,
    Shown, VerifierNow, VerifyRules,
};
use azlin_keys::UnixTime;
use azlin_regbase::{
    AnchorSet, ClientVersion, DayStart, DocumentKey, KeyEpoch, KeyWindow, MetaGroupId, Place,
};
use azlin_registry::{
    dispatch::team_log::RecentTeams,
    entries::team_place,
    session::{
        apply_refresh, prepare_refresh, Grant, RefreshOutcome, RefreshRequest as AtTheLeader,
    },
    testkit::{connection, first_entry, from_map, keys_with, signing_key, Fixture, SeededEntropy},
    Change, DeviceRow, DeviceState, EntryKey, EntryRow, LogOf, RegistryRead,
};
use azlin_seams::{hash48, RestoreEpoch};
use azlin_session::{
    reach, Answered, Ended, Issuers, Keep, KeepFault, LocalTime, Me, NotAlone, NotGivenOut, NotNow,
    NotTaken, QuestionNumber, Reach, Refused, Said, Saved, Session, Show, Signs, Stored, Turn, Who,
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
    teams: RecentTeams,
    index: u64,
    /// How often the storage came back from a backup.
    restores: RestoreEpoch,
    random: SeededEntropy,
    signer: SeedSigner,
    certificate: Certificate,
    map: Map,
}

/// The signed list of the servers, as the device and the servers have it.
struct Map(AnchorSet);

impl Issuers for Map {
    fn gave_out(&self, credential: &Credential) -> Result<(), NotGivenOut> {
        verify_given_out(credential, &self.0).map_err(|_| NotGivenOut)
    }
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
            from: from_map(1),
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
            teams: RecentTeams::new(8),
            index: 1,
            restores: RestoreEpoch::ZERO,
            random,
            signer: SeedSigner::new(credential_key),
            certificate,
            map: Map(anchors),
        }
    }

    /// Answers what came over the connection with this exporter.
    fn answers(&mut self, asked: &Asked, over: u8, after: u64) -> RefreshAnswerWire {
        let request = AtTheLeader {
            wire: RefreshRequest::decode(&asked.0).unwrap(),
            exporter: connection(over),
            restores: self.restores,
            sso: None,
            attestation: None,
        };
        let cmd = prepare_refresh(&mut self.random, request).unwrap();
        self.index += 1;
        let ctx = self.fx.ctx(self.index, START + after);
        let applied = apply_refresh(&self.fx.reg, &self.teams, &ctx, &cmd).unwrap();
        self.fx.commit(&applied).unwrap();
        let answer = match applied.reply {
            RefreshOutcome::Granted(grant) => {
                let credential = self.credential(&grant);
                RefreshAnswerWire::granted(credential, Vec::new(), grant.own)
            }
            RefreshOutcome::Refused(why) => RefreshAnswerWire::refused(why.word(), None, None),
            RefreshOutcome::NotTheNewest { attempt } => RefreshAnswerWire::NotTheNewest { attempt },
        };
        // It goes over the wire.
        RefreshAnswerWire::decode(&answer.encode().unwrap()).unwrap()
    }

    fn credential(&mut self, grant: &Grant) -> Vec<u8> {
        let facts = &grant.facts;
        let issuer = CredentialIssuer::new(
            &self.signer,
            self.certificate.clone(),
            &self.map.0,
            facts.issued_at,
            &mut self.random,
        )
        .unwrap();
        let claims = GrantClaims {
            account: facts.account,
            member: facts.member,
            device: facts.device,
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

    /// How far this server has read the team log.
    fn stand(&self) -> Said<Place> {
        team_place(&self.fx.reg, &self.fx.account, self.restores)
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

    /// The row of the device.
    fn row(&self) -> DeviceRow {
        self.fx.reg.device(&self.fx.device).unwrap().unwrap()
    }

    /// The day on which two computers asked with the key of the device, as the person sees it.
    fn line(&self) -> Option<DayStart> {
        self.row().twice_on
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

/// A program with the key of the device.
struct Device {
    session: Session<Shelf>,
    shelf: Shelf,
    key: DocumentKey,
    random: SeededEntropy,
}

/// The laptop of the owner, as it knows itself from the day on which it was let in.
fn laptop(server: &Server) -> Me {
    let key = device_key().public().id();
    Me {
        account: server.fx.account,
        who: Who::Device {
            device: server.fx.device,
            key,
        },
    }
}

impl Device {
    /// A program that has just started, with what is in this place.
    fn started(server: &Server, shelf: &Shelf) -> Device {
        Device {
            session: Session::open(laptop(server), shelf.clone()),
            shelf: shelf.clone(),
            key: device_key(),
            random: SeededEntropy::new(43),
        }
    }

    /// A device that has its first credential since `START`. It had nothing but its key.
    fn new(server: &mut Server) -> Device {
        let mut device = Device::started(server, &Shelf::default());
        device.renews(server, 0);
        device
    }

    /// The next question of this turn, for the connection of this byte.
    fn asks(&mut self, turn: &Turn<Shelf>, over: u8) -> (Asked, QuestionNumber) {
        let signs = Signs::Key(&self.key);
        let question = turn.question(&connection(over), CLIENT, signs, &mut self.random);
        let question = question.unwrap();
        (Asked(question.request.encode().unwrap()), question.number)
    }

    /// Asks until there is an answer that counts. Nothing gets lost.
    fn asks_until_answered(&mut self, server: &mut Server, after: u64) -> Answered {
        let turn = self.session.begin().unwrap();
        for _ in 0..3 {
            let (asked, number) = self.asks(&turn, 1);
            let answer = server.answers(&asked, 1, after);
            match turn
                .answered(number, answer, &server.map, here(after))
                .unwrap()
            {
                Answered::AskAgain => {}
                answered @ (Answered::Renewed { .. } | Answered::Refused(_)) => return answered,
            }
        }
        panic!("a device knows the number of the servers after one answer");
    }

    /// Gets its next credential.
    fn renews(&mut self, server: &mut Server, after: u64) {
        match self.asks_until_answered(server, after) {
            Answered::Renewed { saved, own, .. } => {
                assert_eq!(saved, Saved::Yes);
                assert_eq!(own[0].device, server.fx.device);
                assert_eq!(own[0].twice_on, server.line());
            }
            other => panic!("{other:?}"),
        }
    }

    /// It gets one credential after the other, and each of them is good.
    fn is_signed_in(&mut self, server: &mut Server, after: u64) {
        for after in after..after + 3 {
            self.renews(server, after);
            assert!(matches!(self.session.show(here(after)), Show::This(_)));
            let given = server.row().last_given.unwrap();
            assert!(!server.row().is_lost(&given.gave), "at {after}");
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

    /// What somebody has who copied the folder of the program. From now on the two are different places.
    fn copied(&self) -> Shelf {
        let record = self.0.lock().unwrap().record.clone();
        Shelf(Arc::new(Mutex::new(OnShelf {
            record,
            ..OnShelf::default()
        })))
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
            Some(record) => Stored::Record(record.clone()),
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

/// The server gives a new credential, and the answer never comes. The device asks again at once, and goes on as if
/// nothing had been: ten times in a row, and also when the question itself was lost. The person hears nothing of it.
#[test]
fn a_lost_answer_to_a_refresh_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    for round in 0..10 {
        let turn = device.session.begin().unwrap();
        let (asked, _) = device.asks(&turn, 1);
        if round % 3 != 2 {
            let _ = server.answers(&asked, 1, 10 + round);
        }
    }
    device.is_signed_in(&mut server, 30);
    assert_eq!(server.line(), None);
}

/// The device gives up on a slow server and asks another one. Then the slow one gets to its question. That changes
/// nothing: the credential that the device has stays good, and nobody hears of a copied key.
#[test]
fn a_question_that_comes_late_takes_nothing_away() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    let turn = device.session.begin().unwrap();
    let (late, given_up) = device.asks(&turn, 1);
    let (asked, number) = device.asks(&turn, 2);
    let answer = server.answers(&asked, 2, 20);
    let answered = turn.answered(number, answer, &server.map, here(20));
    assert!(matches!(answered, Ok(Answered::Renewed { .. })));

    let before = server.row();
    let answer = server.answers(&late, 1, 25);
    assert_eq!(answer, RefreshAnswerWire::NotTheNewest { attempt: 2 });
    assert_eq!(server.row(), before);
    let answered = turn.answered(given_up, answer, &server.map, here(25));
    assert_eq!(answered, Err(NotTaken::GivenUp));
    drop(turn);
    device.is_signed_in(&mut server, 60);
    assert_eq!(server.line(), None);
}

/// The other way round: the slow server was first after all, and its answer comes when the device has asked
/// another one. The device does not take it, because the servers count that credential as lost.
#[test]
fn the_answer_that_came_too_late_is_not_taken() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    let turn = device.session.begin().unwrap();
    let (first, given_up) = device.asks(&turn, 1);
    let late = server.answers(&first, 1, 20);
    let lost = server.row().last_given.unwrap().gave;
    let (second, number) = device.asks(&turn, 2);
    let answer = server.answers(&second, 2, 21);
    assert!(server.row().is_lost(&lost));
    let answered = turn.answered(given_up, late, &server.map, here(22));
    assert_eq!(answered, Err(NotTaken::GivenUp));
    let answered = turn.answered(number, answer, &server.map, here(22));
    assert!(matches!(answered, Ok(Answered::Renewed { .. })));
    drop(turn);
    device.is_signed_in(&mut server, 60);
    assert_eq!(server.line(), None);
}

/// The program ends with a question on its way, and somebody starts it again at once. It does not know how often it
/// has asked, and the servers tell it.
#[test]
fn a_program_that_was_killed_goes_on_with_the_session() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    for after in [10, 20, 30] {
        let turn = device.session.begin().unwrap();
        let (asked, _) = device.asks(&turn, 1);
        drop(turn);
        let _ = server.answers(&asked, 1, after);
        device = Device::started(&server, &device.shelf);
    }
    device.is_signed_in(&mut server, 40);
    assert_eq!(server.line(), None);
}

// ---- the device cannot write, or is not alone ----

/// The new credential does not fit on the disk. This run of the program has it all the same. The next one begins with
/// the old credential, and gets a new one.
#[test]
fn a_full_disk_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    device.shelf.is_full(true);
    let Answered::Renewed { saved, .. } = device.asks_until_answered(&mut server, 10) else {
        panic!("the disk is the only thing that is full");
    };
    assert_eq!(saved, Saved::No(KeepFault::NotWritten));
    assert!(matches!(device.session.show(here(11)), Show::This(_)));

    device = Device::started(&server, &device.shelf);
    device.shelf.is_full(false);
    device.is_signed_in(&mut server, 20);
    assert_eq!(server.line(), None);
}

/// The window and the command line of one program take turns, and each of them takes what the other one got. To the
/// servers they are one computer.
#[test]
fn two_programs_of_one_device_take_turns() {
    let mut server = Server::new();
    let mut window = Device::new(&mut server);
    let mut line = Device::started(&server, &window.shelf);
    for round in 0..4 {
        let after = 100 * (round + 1);
        for (which, one) in [&mut window, &mut line].into_iter().enumerate() {
            // The first look says that the other one was here.
            let said = one.session.begin().err();
            let is_first = round == 0 && which == 0;
            assert_eq!(said, (!is_first).then_some(NotNow::Renewed), "{round}");
            one.renews(&mut server, after);
        }
    }
    assert_eq!(server.line(), None);
}

// ---- somebody has the key ----

/// Somebody has copied the folder and the key of the laptop. Both computers get their credentials for as long as they
/// like, and the list of the devices says to the person on which day that began. When the person takes the device out,
/// it is over for both.
#[test]
fn a_copied_key_is_seen_and_ends_with_the_device() {
    let mut server = Server::new();
    let mut mine = Device::new(&mut server);
    let mut copy = Device::started(&server, &mine.shelf.copied());
    mine.renews(&mut server, HOUR);
    copy.renews(&mut server, HOUR + 1);
    assert_eq!(server.line(), None, "it looks like a lost answer");
    mine.renews(&mut server, 2 * HOUR);
    let today = DayStart::of(time(2 * HOUR));
    assert_eq!(server.line(), Some(today));
    for round in 3..6 {
        copy.renews(&mut server, round * HOUR);
        mine.renews(&mut server, round * HOUR + 1);
    }

    edit(&mut server.fx, |row| row.state = DeviceState::Revoked);
    for one in [&mut mine, &mut copy] {
        assert_eq!(
            one.asks_until_answered(&mut server, 7 * HOUR),
            Answered::Refused(Refused::SignInAgain(Ended::NotKnown))
        );
    }
}

/// A folder that comes back from a backup names an old credential. For the servers that is the same as a copied key.
/// So there is a line, and the device goes on.
#[test]
fn a_folder_from_a_backup_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    let backup = device.shelf.copied();
    device.renews(&mut server, HOUR);
    device.renews(&mut server, 2 * HOUR);
    let mut device = Device::started(&server, &backup);
    device.is_signed_in(&mut server, 3 * HOUR);
    assert_eq!(server.line(), Some(DayStart::of(time(3 * HOUR))));
}

/// A server in between hands on what the device has signed for the connection to it.
#[test]
fn the_question_of_one_connection_is_refused_on_another() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    let turn = device.session.begin().unwrap();
    let (asked, number) = device.asks(&turn, 1);
    let before = server.row();
    let answer = server.answers(&asked, 2, 10);
    assert_eq!(server.row(), before);
    assert_eq!(
        turn.answered(number, answer, &server.map, here(10)),
        Ok(Answered::Refused(Refused::SignInAgain(Ended::NotKnown)))
    );
    drop(turn);
    device.is_signed_in(&mut server, 11);
}

/// A device that was taken out gets no new credential. It keeps what it has, because the word of one server deletes
/// nothing. To its key the registry says the same as to one that it never saw.
#[test]
fn a_device_that_was_taken_out_gets_nothing_new_and_loses_nothing() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    edit(&mut server.fx, |row| row.state = DeviceState::Revoked);
    assert_eq!(
        device.asks_until_answered(&mut server, 10),
        Answered::Refused(Refused::SignInAgain(Ended::NotKnown))
    );
    for device in [&device, &Device::started(&server, &device.shelf)] {
        assert!(matches!(device.session.show(here(11)), Show::This(_)));
    }
}

// ---- the credential is good for something ----

/// The credential that the device shows and the proof that it makes open the connection they were made for, and no
/// other one.
#[test]
fn the_new_credential_opens_the_connection_that_it_is_shown_on() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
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
        verify_credential_bytes(&credential, &shown, &server.map.0, &groups, now, &rules)
    };
    assert_eq!(opens(5).unwrap().device(), Some(server.fx.device));
    assert!(opens(6).is_err());
}

/// Bob is taken out with the next entry of the team log. A server without a connection to the others does not know
/// it, and Anna's laptop, which got its credential after that, asks another one.
#[test]
fn a_server_that_was_cut_off_is_found_out() {
    let mut server = Server::new();
    let cut_off = server.stand();
    let mut device = Device::new(&mut server);
    assert_eq!(device.session.place(), cut_off);
    server.next_entry();
    device.renews(&mut server, HOUR);
    let Said::This(known) = device.session.place() else {
        panic!("it has a credential");
    };
    assert_eq!(reach(&server.stand(), &known), Reach::FarEnough);
    assert_eq!(reach(&cut_off, &known), Reach::Behind);
}

/// The storage was lost and comes back from the backup of an hour ago. It has forgotten two entries of the team log and
/// what it gave to the laptop since. The laptop goes on, and nobody hears of a copied key.
#[test]
fn a_storage_from_a_backup_locks_nobody_out() {
    let mut server = Server::new();
    let mut device = Device::new(&mut server);
    let backup = server.fx.reg.clone();
    server.next_entry();
    device.renews(&mut server, HOUR);
    server.next_entry();
    device.renews(&mut server, HOUR + 60);

    server.fx.reg = backup;
    server.restores = RestoreEpoch::new(1);
    device.is_signed_in(&mut server, 2 * HOUR);
    assert_eq!(server.line(), None);
    assert_eq!(device.session.place(), server.stand());
}
