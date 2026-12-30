//! A group of servers that keeps the team log of one account, while clocks go wrong, servers stop and the whole storage comes back from a copy.
//!
//! The network between the servers is played, and their clocks are. Everything else is what a server runs: the entries are signed with real
//! keys (`azlin-escalate-e2`), each server applies every order to its own rows (`dispatch::apply_batch`), and the leader takes the time of an
//! order from `azlin-timeguard`.
//!
//! A device gets the key of its person only through three doors, and each server is asked at all three:
//!
//! | door | who asks there |
//! |---|---|
//! | `session::apply_refresh` | the device wants a credential |
//! | `check::may` | the device comes with a credential and wants anything at all |
//! | `spaces::give::given` | the device wants the keys of its person |
//!
//! A server asks at the second one before it goes to the third. Here each of them has to say no by itself, so that one mistake opens none.
//!
//! *Example.* Anna's laptop burnt, and with the code on her paper she lets a new one in. For 48 hours all three doors say no on every server.

// Each file of tests is a program of its own and uses a part of this.
#![allow(dead_code)]

use std::collections::BTreeSet;

use azlin_chain::{
    verify_record, ChainId, Head, RestoreNotice, RestoreRefusal, StrictTrust, VerifiedRestore,
};
use azlin_cluster_map::keys::{MapTrust, Uses};
use azlin_contract::native::Right;
use azlin_escalate_e2::account::{verifier, Account};
use azlin_escalate_e2::people::{party, Device, Dice, HasKey as _, Keys, OpenWay};
use azlin_escalate_e2::{check, Fault};
use azlin_escalate_e34::operator::{restore, signed_by, ByTrust, Operator};
use azlin_keys::strong::{self, StrongKeys, Target};
use azlin_proto::units::Millis;
use azlin_regbase::{
    proof_message, AccountId, AccountKind, AnchorSet, AsksFrom, ClientVersion, CosignedBy,
    Cosigner, CredentialNonce, DeviceId, KeyProof, LeaderTime, LogIndex, MemberId, MetaGroupId,
    Place, SealPublic, SignatureSet, SignedBytes, VoterId,
};
use azlin_registry::account::{
    EntitlementError, EntitlementFacts, EntitlementVerifier, KeyRevocationFacts,
    KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier, PolicyDefaults,
};
use azlin_registry::check::{may, About, Asker, Known, May, Places, Reach, Whether, Who, Yes};
use azlin_registry::dispatch::spaces::give::{given, Given};
use azlin_registry::dispatch::spaces::NoMemory;
use azlin_registry::dispatch::team_log::outside::{context as outside_of, who_seals};
use azlin_registry::dispatch::team_log::{
    AddsAs, Append, NotAdded, RecentTeams, TeamLogCmd, TeamLogReply,
};
use azlin_registry::dispatch::tick::TickCmd;
use azlin_registry::dispatch::{apply_batch, Answer, By, Checks, Command, Entry, Stopped};
use azlin_registry::restore::{numbers, out, Plan};
use azlin_registry::rows::ProofOnConnection;
use azlin_registry::session::{
    apply_refresh, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use azlin_registry::testkit::{connection, first_entry, Fixture, FIRST_KEY};
use azlin_registry::{
    each_team_row, registry_digest, AccountPolicy, ApplyCtx, Change, Further, LogOf, MemRegistry,
    PageLimit, RegistryRead as _, StoreError, Sure, TeamKeyOf, TeamRowKey,
};
use azlin_seams::{Epoch, Hash48, KeyId, RestoreEpoch, SetVerifier, Span};
use azlin_teamlog::{
    apply_stored, settle, Op, PasskeyParty, PublicKeys, RawEntry, Signer, TeamState,
};
use azlin_timeguard::rules::TimeRules;
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::{
    assess_sources, time_has_passed, How, Leadership, OperatorId, Passed, SourceCheck,
    SourceReading, Stamp, Stamper, SteadyTime, Sure as Fits, VoterClocks, VoterSays, WallTime,
};
use azlin_wire::values::{Envelope, List, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::{KeyOf, KeysOf, SpaceKeyGet, TeamChange, TeamEntry, WrapKind, WrappedKey};
use azul_crypto::kem::KemPublic;
use azul_crypto::Policy;

/// Somebody else has an account in the same storage. So the table of a restore has more than one row.
const NEIGHBOUR: AccountId = AccountId::from_bytes([9; 16]);

/// How long a program had been running when its story begins.
const UP_FOR: Span = Span::days(30);

// ---- one server ----

/// What the clock of a server shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    /// The time.
    Right,
    /// It is ahead by so much. The signed time from outside is right, so the server can see it.
    Ahead(Span),
    /// It is ahead by so much, and so is the signed time that this server gets. Example: somebody owns the line of the server and the keys of
    /// the time servers. Then the server is sure that its clock is right.
    AheadAndSure(Span),
    /// It is ahead by so much, and no signed time comes through. Example: somebody owns the line of the server. He holds the signed answers back,
    /// and answers the questions for the unsigned time himself.
    AheadAndAlone(Span),
    /// The same, and it is behind by so much.
    BehindAndAlone(Span),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runs {
    Yes,
    No,
}

/// The time in an order, as the leader wrote it.
#[derive(Clone, Copy, Debug)]
struct Written {
    time: LeaderTime,
    /// Whether the servers agree that this time has passed. It stands in the entry beside the time.
    sure: Sure,
}

impl Written {
    const fn by(stamp: &Stamp) -> Written {
        Written {
            time: stamp.time,
            sure: match stamp.sure {
                Fits::Agreed => Sure::Agreed,
                Fits::NotAgreed => Sure::NotAgreed,
            },
        }
    }

    /// The time that an order of the story had before the servers of this group knew it.
    const fn long_ago(time: LeaderTime) -> Written {
        Written {
            time,
            sure: Sure::Agreed,
        }
    }
}

/// What became of the entries that somebody sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Became {
    /// They are in the log.
    Taken,
    /// The servers do not take them now.
    Refused(NotAdded),
}

struct Server {
    id: VoterId,
    runs: Runs,
    clock: Clock,
    /// When its program started, in milliseconds since 1970. The steady clock counts from there.
    started: u64,
    /// The database. It is still there after the program has started again.
    rows: MemRegistry,
    /// The memory of the program.
    teams: RecentTeams,
    /// How many orders of the log are in the rows.
    read: usize,
}

const fn millis(span: Span) -> u64 {
    span.as_secs().saturating_mul(1_000)
}

/// A memory without any team in it.
const fn new_memory() -> RecentTeams {
    RecentTeams::new(1_000)
}

impl Server {
    fn wall(&self, truth: u64) -> WallTime {
        let shows = match self.clock {
            Clock::Right => truth,
            Clock::Ahead(by) | Clock::AheadAndSure(by) | Clock::AheadAndAlone(by) => {
                truth.saturating_add(millis(by))
            }
            Clock::BehindAndAlone(by) => truth.saturating_sub(millis(by)),
        };
        WallTime::from_millis(Millis::new(shows))
    }

    fn steady(&self, truth: u64) -> SteadyTime {
        SteadyTime::after_start(Millis::new(truth.saturating_sub(self.started)))
    }

    /// Three time servers of three operators have just answered, or none of them.
    fn signed_time(&self, truth: u64) -> SourceCheck {
        let now = self.steady(truth);
        let says = match self.clock {
            Clock::Right | Clock::Ahead(_) => truth,
            Clock::AheadAndSure(by) => truth.saturating_add(millis(by)),
            Clock::AheadAndAlone(_) | Clock::BehindAndAlone(_) => {
                return assess_sources(&[], now, TimeRules::PLAN.sources())
            }
        };
        let answers = [1, 2, 3].map(|number| SourceReading {
            source: SourceId::new(number),
            kind: SourceKind::Roughtime,
            operator: OperatorId::new(number),
            time: WallTime::from_millis(Millis::new(says)),
            radius: Millis::new(3_000),
            read_at: now,
        });
        assess_sources(&answers, now, TimeRules::PLAN.sources())
    }

    /// What it tells the leader about its clock.
    fn says(&self, truth: u64) -> VoterSays {
        let wall = self.wall(truth);
        let check = self.signed_time(truth);
        let health = check.health(wall, self.steady(truth), TimeRules::PLAN.sources());
        VoterSays::of(wall, health)
    }

    /// Applies the orders that are not in its rows yet, and gives the answer to the last one.
    fn reads(
        &mut self,
        log: &[(Written, Command)],
        signatures: &SetVerifier,
        passkeys: &PasskeyParty,
    ) -> Result<Option<Answer>, Fault> {
        let mut last = None;
        for (number, (written, order)) in log.iter().enumerate().skip(self.read) {
            // A node writes it down with the entry. A question to this server goes by it, and not by its own clock.
            match written.sure {
                Sure::Agreed => self.rows.agree_until(written.time),
                Sure::NotAgreed => {}
            }
            let checks = checks_with(&self.teams, signatures, passkeys);
            let entry = Entry {
                ctx: context(number + 1, *written)?,
                checks: &checks,
            };
            let asked = asked_for(order);
            let by = match &asked {
                Some((whether, yes)) => By::Asked { whether, yes },
                None => By::Cluster,
            };
            let answers = apply_batch(&mut self.rows, &entry, by, std::slice::from_ref(order))
                .map_err(Fault::at("an order that a server cannot apply"))?;
            self.read = number + 1;
            last = answers.into_iter().next_back().map(|done| done.answer);
        }
        Ok(last)
    }

    fn digest(&self) -> Result<Hash48, Fault> {
        registry_digest(&self.rows).map_err(Fault::at("the hash over all rows"))
    }

    /// Whether some key of this person lies here for the holder of these keys.
    fn has_a_key_for(
        &self,
        account: &AccountId,
        member: MemberId,
        seals_to: KeyId,
    ) -> Result<bool, Fault> {
        let of = TeamKeyOf::Member(member);
        let mut found = false;
        let first = TeamRowKey::first_wrap(of, Epoch::FIRST);
        each_team_row(&self.rows, account, first, |row| {
            let TeamRowKey::Key { of: whose, place } = row.key() else {
                return Ok::<Further, StoreError>(Further::Enough);
            };
            if whose != of {
                return Ok(Further::Enough);
            }
            found |= place.recipient == seals_to;
            Ok(Further::Yes)
        })
        .map_err(Fault::at("reading the wrapped keys"))?;
        Ok(found)
    }
}

/// What every server is started with, and its own memory.
fn checks_with<'a>(
    teams: &'a RecentTeams,
    signatures: &'a SetVerifier,
    passkeys: &'a PasskeyParty,
) -> Checks<'a> {
    Checks {
        entitlement: &SaysNo,
        defaults: &SaysNo,
        operator: &SaysNo,
        key_revocation: &SaysNo,
        signatures,
        passkeys,
        teams,
        spaces: &NoMemory,
    }
}

/// The question that came with an order, and the yes to it. `None`: nobody asked, the leader does its regular work.
///
/// Who somebody is stands in the signature of his entry, and the order looks there. So the yes says only which account it is about.
fn asked_for(order: &Command) -> Option<(Whether, Yes)> {
    let Command::TeamLog(order) = order else {
        return None;
    };
    let change = order.change();
    let whether = Whether {
        asker: Asker::Stranger,
        // The same as the message says (`azlin_wire::question::Ask::right`).
        right: match change.by {
            AddsAs::Member => Right::Signed,
            AddsAs::Invited { .. } | AddsAs::First { .. } => Right::Joining,
            AddsAs::Recovering => Right::Recovering,
        },
        about: About::Account,
    };
    let yes = Yes {
        owner: Some(change.account),
        space: None,
        places: Places::default(),
    };
    Some((whether, yes))
}

/// What a server knows about an order beside the order itself.
fn context(number: usize, written: Written) -> Result<ApplyCtx, Fault> {
    let Written { time, sure } = written;
    let number = u64::try_from(number).map_err(Fault::at("the number of an order"))?;
    Ok(ApplyCtx::new(
        MetaGroupId::FIRST,
        LogIndex::new(number),
        time,
        sure,
    ))
}

/// Takes no word of the operator and none of the service for payments. No story has one.
struct SaysNo;

impl EntitlementVerifier for SaysNo {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &AccountId,
        _: &AnchorSet,
        _: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::KeyRevoked)
    }
}

impl OperatorVerifier for SaysNo {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &MapTrust,
        _: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl KeyRevocationVerifier for SaysNo {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &MapTrust,
        _: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl PolicyDefaults for SaysNo {
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
        Fixture::new().account_row(NEIGHBOUR, kind).policy
    }
}

// ---- who asks ----

/// A device that asks for a key. It proves with its own key that it is the one, once: all servers get the same proof.
pub struct Asks {
    account: AccountId,
    member: MemberId,
    device: DeviceId,
    seals_to: KeyId,
    proof: ProofOnConnection,
}

impl Asks {
    /// This device comes.
    pub fn of(account: AccountId, device: &Device, dice: &mut Dice) -> Result<Asks, Fault> {
        let exporter = connection(1);
        let from = AsksFrom::Device {
            device: device.id,
            last: None,
            attempt: FIRST_QUESTION,
        };
        let text = proof_message(&from, &account, &exporter);
        let signature = SignatureSet::from_bytes(&device.sign(&text, dice)?)
            .map_err(Fault::at("the proof of a device"))?;
        Ok(Asks {
            account,
            member: device.of,
            device: device.id,
            seals_to: id_of(&device.keys.public),
            proof: ProofOnConnection {
                exporter,
                proof: KeyProof {
                    signature,
                    hardware: None,
                },
            },
        })
    }

    const fn who(&self) -> Who {
        Who {
            account: self.account,
            member: self.member,
            device: Some(self.device),
        }
    }

    /// What it knows about itself in a credential that was given out at `place` of the team log.
    fn known(&self, server: &Server, place: Place) -> Result<Known, Fault> {
        Ok(Known {
            who: self.who(),
            nonce: NONCE,
            signed_with: FIRST_KEY,
            rules: rules_of(server, &self.account)?,
            place,
            reach: Reach::AllOfThePerson,
            since: LeaderTime::from_secs(0),
            // Its time never ends. What says no has to be something else.
            until: LeaderTime::from_secs(u64::MAX),
            signed_in: None,
        })
    }
}

const NONCE: CredentialNonce = CredentialNonce::from_bytes([1; 16]);

/// A device that has no credential yet asks for the first time.
const FIRST_QUESTION: u32 = 1;

fn rules_of(server: &Server, account: &AccountId) -> Result<azlin_regbase::PolicyEpoch, Fault> {
    let row = server
        .rows
        .account(account)
        .map_err(Fault::at("reading an account"))?;
    Ok(row
        .ok_or_else(|| Fault::new("a server without the account"))?
        .policy_epoch)
}

fn id_of(keys: &PublicKeys) -> KeyId {
    KeyId::of_sealing(keys.columns().suite(), keys.columns().kem_pub())
}

/// What a server hands out when a device asks for the keys of its person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandsOut {
    /// A key that is sealed to the device, or to a way back of the person: whoever has the paper opens that one.
    AKey,
    /// None that anybody can open who does not have the newest key of the person.
    NoKey,
}

/// What a device hears at the three doors of one server.
#[derive(Debug)]
struct Doors {
    server: VoterId,
    credential: RefreshOutcome,
    may: May,
    keys: HandsOut,
}

impl Doors {
    fn all_shut(&self) -> bool {
        let credential = match &self.credential {
            RefreshOutcome::Refused(_) | RefreshOutcome::NotTheNewest { .. } => true,
            RefreshOutcome::Granted(_) => false,
        };
        credential && is_no(&self.may) && self.keys == HandsOut::NoKey
    }

    fn all_open(&self) -> bool {
        let credential = match &self.credential {
            RefreshOutcome::Granted(_) => true,
            RefreshOutcome::Refused(_) | RefreshOutcome::NotTheNewest { .. } => false,
        };
        credential && !is_no(&self.may) && self.keys == HandsOut::AKey
    }
}

/// Whether this is anything but a yes.
pub fn is_no(may: &May) -> bool {
    match may {
        May::Yes(_) => false,
        May::Never | May::Smaller | May::Ended | May::Behind | May::Expired | May::Revoked(_) => {
            true
        }
    }
}

// ---- the group ----

struct Leader {
    id: VoterId,
    stamper: Stamper,
    voters: VoterClocks,
}

/// The servers, and what stands in the log between them.
pub struct Group {
    account: AccountId,
    signatures: SetVerifier,
    passkeys: PasskeyParty,
    servers: Vec<Server>,
    leader: Leader,
    /// The time in milliseconds since 1970, whatever the clocks show.
    truth: u64,
    /// The orders, each with the time that its leader wrote into it.
    log: Vec<(Written, Command)>,
    /// The latest time in the log.
    last: LeaderTime,
    /// The team log as somebody reads it who makes a change: he has to know for whom to wrap a key.
    team: TeamState,
    /// How many entries of the story are in the team log.
    sent: usize,
    /// What seals the keys that go with a change.
    seals: Seals,
    /// The number of the newest restore. The leader knows it from the signed records of the operator.
    restores: RestoreEpoch,
}

impl Group {
    /// So many servers. All of them have read the log of the story so far, and the first one leads.
    pub fn of(servers: u64, account: &Account) -> Result<Group, Fault> {
        let truth = millis(Span::secs(account.now().as_secs()));
        let started = truth.saturating_sub(millis(UP_FOR));
        let leader = VoterId::new(1);
        let begun = LeaderTime::from_secs(0);
        let mut group = Group {
            account: account.number(),
            signatures: verifier(),
            passkeys: party(),
            servers: vec![Server {
                id: leader,
                runs: Runs::Yes,
                clock: Clock::Right,
                started,
                rows: empty_storage(account.number()),
                teams: new_memory(),
                read: 0,
            }],
            leader: Leader {
                id: leader,
                stamper: Stamper::taking_office(leader, begun, TimeRules::PLAN),
                voters: voters_of(&[leader])?,
            },
            truth,
            log: Vec::new(),
            last: begun,
            team: TeamState::empty(account.number()),
            sent: 0,
            seals: Seals::new()?,
            restores: RestoreEpoch::ZERO,
        };
        // One server applies the story, each entry at the time that it has there. The others get the same rows.
        while let Some((entries, at)) = group.next_change(account) {
            match group.adds(&entries, Written::long_ago(at))? {
                Became::Taken => {}
                Became::Refused(why) => return Err(refused(&entries, &why)),
            }
        }
        let first = group
            .servers
            .first()
            .ok_or_else(|| Fault::new("a group without a server"))?;
        let (rows, read) = (first.rows.clone(), first.read);
        group.servers.extend((2..=servers).map(|number| Server {
            id: VoterId::new(number),
            runs: Runs::Yes,
            clock: Clock::Right,
            started,
            rows: rows.clone(),
            teams: new_memory(),
            read,
        }));
        group.leads(1)?;
        group.regular_work()?;
        Ok(group)
    }

    // ---- time, clocks, servers that stop ----

    /// Time passes, and no order is written.
    pub fn passes(&mut self, time: Span) {
        self.truth = self.truth.saturating_add(millis(time));
    }

    /// The time, whatever the clocks show.
    pub fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(self.truth / 1_000)
    }

    /// The clock of this server shows something else from now on.
    pub fn sets_clock(&mut self, server: u64, clock: Clock) -> Result<(), Fault> {
        self.server(server)?.clock = clock;
        Ok(())
    }

    /// The program of this server ends. What it has written is still there.
    pub fn stops(&mut self, server: u64) -> Result<(), Fault> {
        self.server(server)?.runs = Runs::No;
        Ok(())
    }

    /// The program of this server starts, also when it ran until now. Its memory is empty and its steady clock begins at zero. The orders
    /// that it missed come with the next one. If it led before, it takes office again.
    pub fn starts_again(&mut self, server: u64) -> Result<(), Fault> {
        let truth = self.truth;
        let started = self.server(server)?;
        started.runs = Runs::Yes;
        started.started = truth;
        started.teams = new_memory();
        if self.leader.id == VoterId::new(server) {
            self.leads(server)?;
        }
        Ok(())
    }

    /// This server leads from now on.
    pub fn leads(&mut self, server: u64) -> Result<(), Fault> {
        let id = VoterId::new(server);
        let voters: Vec<VoterId> = self.servers.iter().map(|server| server.id).collect();
        self.leader = Leader {
            id,
            stamper: Stamper::taking_office(id, self.last, TimeRules::PLAN),
            voters: voters_of(&voters)?,
        };
        Ok(())
    }

    /// Whether the leader goes on leading, as far as its clock is concerned.
    pub fn leadership(&self) -> Result<Leadership, Fault> {
        let steady = self.at_the_leader()?.steady(self.truth);
        Ok(self.leader.stamper.leadership(steady, &self.leader.voters))
    }

    /// Whether a time has passed, as the leader counts the voices.
    pub fn has_passed(&self, time: LeaderTime) -> Result<Passed, Fault> {
        let steady = self.at_the_leader()?.steady(self.truth);
        let rules = TimeRules::PLAN;
        Ok(time_has_passed(
            time,
            &self.leader.voters,
            steady,
            rules.voters(),
        ))
    }

    /// The time that the leader would write into an order now. Before that it hears the clocks of all who run.
    pub fn stamp(&mut self) -> Result<Stamp, Fault> {
        let truth = self.truth;
        let me = self.leader.id;
        let leads = self.at_the_leader()?;
        let (wall, steady, check) = (
            leads.wall(truth),
            leads.steady(truth),
            leads.signed_time(truth),
        );
        let others: Vec<(VoterId, VoterSays)> = self
            .running()
            .filter(|server| server.id != me)
            .map(|server| (server.id, server.says(truth)))
            .collect();
        let Leader {
            stamper, voters, ..
        } = &mut self.leader;
        for (server, says) in others {
            let _ = voters.note(server, says, steady);
        }
        Ok(stamper.next(wall, steady, &check, voters))
    }

    fn server(&mut self, number: u64) -> Result<&mut Server, Fault> {
        let id = VoterId::new(number);
        self.servers
            .iter_mut()
            .find(|server| server.id == id)
            .ok_or_else(|| Fault(format!("there is no server {number}")))
    }

    fn running(&self) -> impl Iterator<Item = &Server> + '_ {
        self.servers
            .iter()
            .filter(|server| server.runs == Runs::Yes)
    }

    fn at_the_leader(&self) -> Result<&Server, Fault> {
        self.running()
            .find(|server| server.id == self.leader.id)
            .ok_or_else(|| Fault::new("the server that leads is off"))
    }

    // ---- orders ----

    /// The leader writes an order with this time into the log. Every server that runs applies it, and all of them have the same rows and the
    /// same answer afterwards.
    ///
    /// # Errors
    ///
    /// Not more than half of the servers run, or two of them have come to different rows.
    fn commits(&mut self, written: Written, order: Command) -> Result<Answer, Fault> {
        if self.running().count() <= self.servers.len() / 2 {
            return Err(Fault::new("no more than half of the servers run"));
        }
        self.log.push((written, order));
        self.last = written.time;
        let mut first: Option<(Option<Answer>, Hash48)> = None;
        for server in &mut self.servers {
            if server.runs == Runs::No {
                continue;
            }
            let answer = server.reads(&self.log, &self.signatures, &self.passkeys)?;
            let mine = (answer, server.digest()?);
            match &first {
                None => first = Some(mine),
                Some(other) if *other == mine => {}
                Some(_) => return Err(Fault::new("two servers read two things out of one log")),
            }
        }
        first
            .and_then(|(answer, _)| answer)
            .ok_or_else(|| Fault::new("an order without an answer"))
    }

    /// The regular work: what is due by now counts. It says where the leader had the time from. When the servers do not agree on the time, no
    /// server does anything with the order.
    pub fn regular_work(&mut self) -> Result<How, Fault> {
        let stamp = self.stamp()?;
        let order = Command::Tick(TickCmd {
            limit: PageLimit::MAX,
        });
        let done = match self.commits(Written::by(&stamp), order)? {
            Answer::Tick(done) => done,
            Answer::Stopped(Stopped::TimeNotAgreed) => return Ok(stamp.how),
            other => {
                return Err(Fault(format!(
                    "the regular work has another answer: {other:?}"
                )))
            }
        };
        let teams = done.teams.map_err(Fault::at("the lists of people"))?;
        check(
            "the rows say the same as the lists",
            teams.contradictions.is_empty(),
        )?;
        done.begins
            .map_err(Fault::at("the devices that nobody let in"))?;
        Ok(stamp.how)
    }

    /// The servers get the entries of the story that they do not have yet, and take all of them.
    pub fn hears(&mut self, account: &Account) -> Result<(), Fault> {
        while let Some((entries, _)) = self.next_change(account) {
            let written = Written::by(&self.stamp()?);
            match self.adds(&entries, written)? {
                Became::Taken => {}
                Became::Refused(why) => return Err(refused(&entries, &why)),
            }
        }
        Ok(())
    }

    /// The servers get the next entries of the story, and may refuse them. Then the same entries can be sent again later.
    pub fn is_sent(&mut self, account: &Account) -> Result<Became, Fault> {
        let (entries, _) = self
            .next_change(account)
            .ok_or_else(|| Fault::new("the story has no new entry"))?;
        let written = Written::by(&self.stamp()?);
        self.adds(&entries, written)
    }

    /// Somebody sends the next entries of the story, and with them a key that is wrapped to this device. Why the servers do not take it.
    pub fn refuse_a_key_for(
        &mut self,
        account: &Account,
        device: &Device,
    ) -> Result<NotAdded, Fault> {
        let (entries, _) = self
            .next_change(account)
            .ok_or_else(|| Fault::new("the story has no new entry"))?;
        let written = Written::by(&self.stamp()?);
        let at = written.time;
        let after = self.team_after(&entries, at)?;
        let mut keys = self.seals.keys_with(&entries, &after, at)?;
        let member = after
            .member(&device.of)
            .ok_or_else(|| Fault::new("nobody has this id"))?;
        keys.push(self.seals.wrapped(
            &after,
            who_seals(&entries),
            OneKey {
                of: KeyOf::Member { member: member.id },
                kind: WrapKind::MemberKey,
                epoch: member.key_epoch,
            },
            &Receiver::holding(&device.keys.public),
        )?);
        match self.commits(written, append(self.account, &entries, keys)?)? {
            Answer::TeamLog(TeamLogReply::Refused(why)) => Ok(why),
            other => Err(Fault(format!(
                "a key for a device that waits was taken: {other:?}"
            ))),
        }
    }

    fn adds(&mut self, entries: &[RawEntry], written: Written) -> Result<Became, Fault> {
        let at = written.time;
        let after = self.team_after(entries, at)?;
        let keys = self.seals.keys_with(entries, &after, at)?;
        match self.commits(written, append(self.account, entries, keys)?)? {
            Answer::TeamLog(TeamLogReply::Added(_)) => {}
            Answer::TeamLog(TeamLogReply::Refused(why)) => return Ok(Became::Refused(why)),
            other => {
                let first = entries.first().map(|entry| entry.op.name());
                return Err(Fault(format!("the servers refuse {first:?}: {other:?}")));
            }
        }
        self.team = after;
        self.sent += entries.len();
        Ok(Became::Taken)
    }

    fn team_after(&self, entries: &[RawEntry], at: LeaderTime) -> Result<TeamState, Fault> {
        let mut team = self.team.clone();
        for entry in entries {
            apply_stored(&mut team, entry, at).map_err(Fault::at("reading an entry"))?;
        }
        settle(&mut team, at);
        Ok(team)
    }

    /// The entries that go in together, and the time that the story gave them.
    fn next_change(&self, account: &Account) -> Option<(Vec<RawEntry>, LeaderTime)> {
        let rest = account.log().get(self.sent..)?;
        let (first, at) = rest.first()?;
        let follows = rest.get(1).is_some_and(|(next, _)| {
            let new_person = matches!(first.op, Op::Genesis { .. } | Op::MemberJoin { .. });
            let new_key = matches!(first.op, Op::DeviceRemove { .. })
                && matches!(next.op, Op::MemberRekey { .. });
            next.signer == first.signer && (new_person || new_key)
        });
        let many = if follows { 2 } else { 1 };
        let entries = rest.iter().take(many).map(|(entry, _)| entry.clone());
        Some((entries.collect(), *at))
    }

    // ---- the doors ----

    /// Every server that runs says no at each door, and has no key for the device. Each looks at its own clock.
    pub fn nobody_opens(&self, when: &str, asks: &Asks) -> Result<(), Fault> {
        self.doors_are_shut(when, asks)?;
        for server in self.running() {
            if server.has_a_key_for(&asks.account, asks.member, asks.seals_to)? {
                return Err(Fault(format!(
                    "{when}: a key for the device lies on server {}",
                    server.id
                )));
            }
        }
        Ok(())
    }

    /// The same without a look at the keys that lie behind the doors.
    pub fn doors_are_shut(&self, when: &str, asks: &Asks) -> Result<(), Fault> {
        for server in self.running() {
            let doors = self.doors(server, asks)?;
            if !doors.all_shut() {
                return Err(Fault(format!("{when}: a door is open: {doors:?}")));
            }
        }
        Ok(())
    }

    /// This one server says no at each door.
    pub fn is_shut_at(&self, server: u64, asks: &Asks) -> Result<bool, Fault> {
        let id = VoterId::new(server);
        let mut running = self.running();
        let server = running
            .find(|server| server.id == id)
            .ok_or_else(|| Fault::new("a server that is off lets nobody in"))?;
        Ok(self.doors(server, asks)?.all_shut())
    }

    /// Every server that runs lets the device in at each door.
    pub fn everybody_opens(&self, when: &str, asks: &Asks) -> Result<(), Fault> {
        for server in self.running() {
            let doors = self.doors(server, asks)?;
            if !doors.all_open() {
                return Err(Fault(format!("{when}: a door is shut: {doors:?}")));
            }
        }
        Ok(())
    }

    /// The device waits on every server, and all of them know the same end.
    pub fn waits_until(&self, asks: &Asks) -> Result<LeaderTime, Fault> {
        let mut ends = BTreeSet::new();
        for server in self.running() {
            match self.credential(server, asks)? {
                RefreshOutcome::Refused(RefreshRefusal::DevicePending {
                    hold_until: Some(until),
                }) => ends.insert(until),
                other => return Err(Fault(format!("the device does not wait: {other:?}"))),
            };
        }
        let end = ends.first().copied();
        check("all servers know the same end", ends.len() == 1)?;
        end.ok_or_else(|| Fault::new("a group without a server"))
    }

    /// The device is out on every server, and not only until some day: it hears the same as one that never was there.
    pub fn is_out(&self, when: &str, asks: &Asks) -> Result<(), Fault> {
        self.nobody_opens(when, asks)?;
        self.is_unknown(when, asks)
    }

    /// No server knows the device any more when it asks for a credential. One that waits hears when its wait ends.
    fn is_unknown(&self, when: &str, asks: &Asks) -> Result<(), Fault> {
        for server in self.running() {
            let says = self.credential(server, asks)?;
            if says != RefreshOutcome::Refused(RefreshRefusal::Unauthorized) {
                return Err(Fault(format!("{when}: server {} says {says:?}", server.id)));
            }
        }
        Ok(())
    }

    /// Every server says no to a credential that was given out earlier, at this place of the team log.
    pub fn nobody_takes(&self, what: &str, asks: &Asks, place: Place) -> Result<(), Fault> {
        for server in self.running() {
            let may = self.may(server, asks.known(server, place)?, Right::Own)?;
            if !is_no(&may) {
                return Err(Fault(format!("{what}: server {} says {may}", server.id)));
            }
        }
        Ok(())
    }

    fn doors(&self, server: &Server, asks: &Asks) -> Result<Doors, Fault> {
        let end = self.end_of_the_log(server)?;
        Ok(Doors {
            server: server.id,
            credential: self.credential(server, asks)?,
            may: self.may(server, asks.known(server, end)?, Right::Own)?,
            keys: self.hands_out(server, asks)?,
        })
    }

    fn credential(&self, server: &Server, asks: &Asks) -> Result<RefreshOutcome, Fault> {
        let subject = RefreshSubject::Device {
            device: asks.device,
            proof: asks.proof.clone(),
            last: None,
            attempt: FIRST_QUESTION,
        };
        self.refresh(server, subject)
    }

    /// The device asks for every key of its person.
    fn hands_out(&self, server: &Server, asks: &Asks) -> Result<HandsOut, Fault> {
        let checks = checks_with(&server.teams, &self.signatures, &self.passkeys);
        let ask = SpaceKeyGet {
            of: KeysOf::Owner,
            from: Epoch::FIRST,
            after: Setting::Unset,
        };
        let now = server.wall(self.truth).whole_secs();
        let gets = given(&server.rows, &checks, &asks.who(), &self.account, &ask, now)
            .map_err(Fault::at("asking for the keys of a person"))?;
        let part = match gets {
            Given::Keys(part) => part,
            Given::Not(_) => return Ok(HandsOut::NoKey),
            Given::Note(_) | Given::Missing { .. } | Given::RequestProof { .. } => {
                return Err(Fault::new("an answer to another question"))
            }
        };
        let can_be_opened = |key: &WrappedKey| match key.kind {
            // These are sealed to a key of the person, and that is the one that the device does not have.
            WrapKind::Older | WrapKind::Names => false,
            WrapKind::MemberKey
            | WrapKind::Recovery
            | WrapKind::Escrow
            | WrapKind::GroupKey
            | WrapKind::SpaceKey => true,
        };
        Ok(if part.keys.iter().any(can_be_opened) {
            HandsOut::AKey
        } else {
            HandsOut::NoKey
        })
    }

    /// The newest entry of the team log on this server, as a credential names it.
    fn end_of_the_log(&self, server: &Server) -> Result<Place, Fault> {
        let end = server
            .rows
            .log_end(&self.account, &LogOf::Team)
            .map_err(Fault::at("reading the end of a log"))?
            .ok_or_else(|| Fault::new("an account without an entry"))?;
        Ok(Place {
            seq: end.key.seq,
            hash: end.hash,
            restores: self.restores,
        })
    }

    fn refresh(&self, server: &Server, subject: RefreshSubject) -> Result<RefreshOutcome, Fault> {
        let cmd = RefreshCmd {
            account: self.account,
            subject,
            nonce: NONCE,
            client: ClientVersion::new(1, 0, 0),
            restores: self.restores,
            sso: None,
            attestation: None,
        };
        // As if this server led and nobody held its clock.
        let now = Written::long_ago(server.wall(self.truth).whole_secs());
        let ctx = context(self.log.len() + 1, now)?;
        let applied = apply_refresh(&server.rows, &server.teams, &ctx, &cmd)
            .map_err(Fault::at("asking for a credential"))?;
        Ok(applied.reply)
    }

    fn may(&self, server: &Server, known: Known, right: Right) -> Result<May, Fault> {
        let now = server.wall(self.truth).whole_secs();
        let whether = Whether {
            // given out a moment ago
            asker: Asker::Known(Box::new(Known {
                since: now,
                ..known
            })),
            right,
            about: About::Account,
        };
        may(&server.rows, &server.teams, &whether, now).map_err(Fault::at("asking for a right"))
    }

    // ---- somebody without a device ----

    /// Somebody proves with the code on a paper, or with two cards, that he is this person, and gets what each server gives him.
    pub fn answers_to(
        &self,
        member: MemberId,
        way: &OpenWay,
        dice: &mut Dice,
    ) -> Result<Vec<RefreshOutcome>, Fault> {
        let exporter = connection(2);
        let text = proof_message(&AsksFrom::Recovery(member), &self.account, &exporter);
        let signature = SignatureSet::from_bytes(&way.sign(&text, dice)?)
            .map_err(Fault::at("the proof of a way back"))?;
        let subject = RefreshSubject::Recovering {
            member,
            way: way.way(),
            proof: ProofOnConnection {
                exporter,
                proof: KeyProof {
                    signature,
                    hardware: None,
                },
            },
        };
        self.running()
            .map(|server| self.refresh(server, subject.clone()))
            .collect()
    }

    /// What each server says to a credential without a device that reaches no further than this.
    pub fn answers_without_a_device(
        &self,
        member: MemberId,
        reach: &Reach,
        right: Right,
    ) -> Result<Vec<May>, Fault> {
        let say = |server: &Server| {
            let known = Known {
                who: Who {
                    account: self.account,
                    member,
                    device: None,
                },
                nonce: NONCE,
                signed_with: FIRST_KEY,
                rules: rules_of(server, &self.account)?,
                place: self.end_of_the_log(server)?,
                reach: reach.clone(),
                since: LeaderTime::from_secs(0),
                until: LeaderTime::from_secs(u64::MAX),
                signed_in: None,
            };
            self.may(server, known, right)
        };
        self.running().map(say).collect()
    }
}

fn refused(entries: &[RawEntry], why: &NotAdded) -> Fault {
    let first = entries.first().map(|entry| entry.op.name());
    Fault(format!("the servers refuse {first:?}: {why:?}"))
}

fn voters_of(voters: &[VoterId]) -> Result<VoterClocks, Fault> {
    VoterClocks::new(voters).map_err(Fault::at("the voters of a group"))
}

/// The account of the story, which nobody has written an entry for, and somebody else's.
fn empty_storage(account: AccountId) -> MemRegistry {
    let fx = Fixture::new();
    let mut rows = MemRegistry::default();
    rows.seed(&[
        Change::PutAccount(fx.account_row(account, AccountKind::Team)),
        Change::PutAccount(fx.account_row(NEIGHBOUR, AccountKind::Team)),
        Change::AddEntry(first_entry(NEIGHBOUR)),
    ]);
    rows
}

// ---- what somebody sends ----

fn append(
    account: AccountId,
    entries: &[RawEntry],
    keys: Vec<WrappedKey>,
) -> Result<Command, Fault> {
    let first = entries
        .first()
        .ok_or_else(|| Fault::new("a change without an entry"))?;
    let sent = entries
        .iter()
        .map(sent)
        .collect::<Result<Vec<_>, Fault>>()?;
    Ok(Command::TeamLog(TeamLogCmd::Append(Append {
        account,
        by: adds_as(first),
        change: TeamChange {
            entries: List::new(sent).ok_or_else(|| Fault::new("too many entries"))?,
            keys: List::new(keys).ok_or_else(|| Fault::new("too many keys"))?,
            note: Setting::Unset,
        },
    })))
}

fn adds_as(first: &RawEntry) -> AddsAs {
    if let Op::MemberJoin { member, .. } = &first.op {
        return AddsAs::Invited { member: *member };
    }
    if matches!(first.op, Op::Genesis { .. }) {
        return AddsAs::First { invitation: None };
    }
    match first.signer {
        Signer::Recovery { .. } => AddsAs::Recovering,
        Signer::Device(_) | Signer::DelegateKey(_) | Signer::PaymentsKey => AddsAs::Member,
    }
}

/// An entry as it goes over the network.
fn sent(entry: &RawEntry) -> Result<TeamEntry, Fault> {
    let too_long = || Fault::new("an entry that is too long for a message");
    let along = |(by, signatures): &(CosignedBy, Vec<u8>)| {
        let signatures = SignatureSet::from_bytes(signatures)
            .map_err(Fault::at("the signature of somebody who signs along"))?;
        Ok(Cosigner {
            by: *by,
            signatures,
        })
    };
    let along = entry
        .cosigs
        .iter()
        .map(along)
        .collect::<Result<Vec<Cosigner>, Fault>>()?;
    Ok(TeamEntry {
        entry: TeamEntryBytes::new(entry.preimage.clone()).ok_or_else(too_long)?,
        signatures: Signatures::new(entry.sig.clone()).ok_or_else(too_long)?,
        cosigners: List::new(along).ok_or_else(too_long)?,
        passkeys: List::new(entry.passkeys.clone()).ok_or_else(too_long)?,
        names: Setting::Unset,
    })
}

/// A key of a person, or the key of the names in the log, which somebody seals.
#[derive(Clone, Copy, Debug)]
struct OneKey {
    of: KeyOf,
    kind: WrapKind,
    epoch: Epoch,
}

/// For whom somebody seals a key.
struct Receiver {
    id: KeyId,
    key: KemPublic,
}

impl Receiver {
    /// A device, or a later key of the same person.
    fn holding(keys: &PublicKeys) -> Receiver {
        Receiver {
            id: id_of(keys),
            key: KemPublic {
                suite: keys.columns().suite(),
                bytes: keys.columns().kem_pub().to_vec(),
            },
        }
    }

    fn way(key: &SealPublic) -> Receiver {
        Receiver {
            id: KeyId::of_sealing(key.suite(), key.keys()),
            key: KemPublic {
                suite: key.suite(),
                bytes: key.keys().to_vec(),
            },
        }
    }
}

/// Seals the keys that go with a change.
///
/// No server opens an envelope, and in the step that takes it each one reads only the outside: whose key it is, for whom, and which device has
/// sealed it. All of that is true here. Inside is no key, and the signature is the one of a key that nobody has: the server that somebody talks
/// to looks at it before the group hears of the change, and that is another test (`team_log::door`).
struct Seals {
    signs: StrongKeys,
    dice: Dice,
}

impl Seals {
    fn new() -> Result<Seals, Fault> {
        let mut dice = Dice::new(48);
        let drawn = Keys::draw(&mut dice)?;
        let signs =
            StrongKeys::from_bundle(&drawn.bundle).map_err(Fault::at("a key that signs"))?;
        Ok(Seals { signs, dice })
    }

    /// One key, sealed by this device for this receiver. `team` is the log with the change.
    fn wrapped(
        &mut self,
        team: &TeamState,
        by: Option<DeviceId>,
        key: OneKey,
        to: &Receiver,
    ) -> Result<WrappedKey, Fault> {
        let by = by.ok_or_else(|| Fault::new("a key that no device can have sealed"))?;
        let envelope = |bytes: Vec<u8>| {
            Envelope::new(bytes).ok_or_else(|| Fault::new("an envelope that is too long"))
        };
        let OneKey { of, kind, epoch } = key;
        let empty = WrappedKey {
            kind,
            epoch,
            recipient: to.id,
            of,
            envelope: envelope(vec![0; 40])?,
        };
        let says = outside_of(team, &empty)
            .ok_or_else(|| Fault(format!("the log names no such key: {key:?}")))?;
        let sealed = strong::wrap(
            &Policy::strongest(),
            &Target {
                to: &to.key,
                ctx: &says,
            },
            b"no key",
            &strong::Signer {
                device: &by,
                keys: &self.signs,
            },
            self.dice.entropy(),
        )
        .map_err(Fault::at("sealing a key"))?;
        Ok(WrappedKey {
            envelope: envelope(sealed.to_bytes())?,
            ..empty
        })
    }

    /// The keys that go with a change: whoever makes it wraps the key of the person to each of her devices that counts, and to each of her
    /// ways back. Whoever opens the account wraps the key of its names to its owner.
    fn keys_with(
        &mut self,
        entries: &[RawEntry],
        team: &TeamState,
        now: LeaderTime,
    ) -> Result<Vec<WrappedKey>, Fault> {
        let by = who_seals(entries);
        let mut persons = BTreeSet::new();
        let mut rekeyed = BTreeSet::new();
        let mut opens = None;
        for entry in entries {
            if let Op::MemberRekey { member, .. } = &entry.op {
                rekeyed.insert(*member);
            }
            if let Op::Genesis { owner, .. } = &entry.op {
                opens = Some(*owner);
            }
            if let Op::Genesis { owner: member, .. }
            | Op::MemberJoin { member, .. }
            | Op::MemberRekey { member, .. }
            | Op::RecoverySet { member, .. } = &entry.op
            {
                persons.insert(*member);
            }
            if let Op::DeviceAdd { member, device, .. } = &entry.op {
                if team.device_is_active_at(device, now) {
                    persons.insert(*member);
                }
            }
        }
        let mut keys = Vec::new();
        for person in persons {
            let row = team
                .member(&person)
                .ok_or_else(|| Fault::new("nobody has this id"))?;
            let newest = row
                .keys
                .as_ref()
                .ok_or_else(|| Fault::new("a person without a key"))?;
            let of = |kind, epoch| OneKey {
                of: KeyOf::Member { member: person },
                kind,
                epoch,
            };
            let devices = team.devices_of(&person);
            for device in devices.filter(|device| device.state.is_active_at(now)) {
                let to = Receiver::holding(&device.keys);
                keys.push(self.wrapped(team, by, of(WrapKind::MemberKey, row.key_epoch), &to)?);
            }
            for set in team.ways_of(&person) {
                for way in set.ways.values() {
                    let to = Receiver::way(&way.seal);
                    keys.push(self.wrapped(
                        team,
                        by,
                        of(WrapKind::Recovery, row.key_epoch),
                        &to,
                    )?);
                }
            }
            if let Some(before) = row.key_epoch.prev().filter(|_| rekeyed.contains(&person)) {
                let to = Receiver::holding(newest);
                keys.push(self.wrapped(team, by, of(WrapKind::Older, before), &to)?);
            }
            if opens == Some(person) {
                let names = OneKey {
                    of: KeyOf::Names,
                    kind: WrapKind::Names,
                    epoch: Epoch::FIRST,
                };
                keys.push(self.wrapped(team, by, names, &Receiver::holding(newest))?);
            }
        }
        Ok(keys)
    }
}

// ---- the storage burns down ----

/// A copy of the whole storage.
pub struct Backup {
    rows: MemRegistry,
    /// How many entries of the story are in it.
    pub entries: usize,
    /// The newest entry in it.
    pub end: Place,
}

/// What the operator has signed about a restore, and the key that every device trusts him with.
pub struct Restored {
    /// The record, as a device reads it.
    pub notice: RestoreNotice,
    trust: ByTrust,
}

impl Restored {
    /// Whom a device believes when somebody says that the storage was set back.
    pub fn trust(&self) -> StrictTrust<'_> {
        StrictTrust::new(&self.trust)
    }

    /// A device checks the record.
    pub fn believed(&self) -> Result<VerifiedRestore, RestoreRefusal> {
        verify_record(&self.notice, &self.trust())
    }
}

impl Group {
    /// Somebody makes a copy of the storage now.
    pub fn backup(&self) -> Result<Backup, Fault> {
        let server = self.at_the_leader()?;
        Ok(Backup {
            rows: server.rows.clone(),
            entries: self.sent,
            end: self.end_of_the_log(server)?,
        })
    }

    /// All servers have burnt down. The operator signs a restore, and new servers begin with the rows of the copy.
    ///
    /// One thing did not burn: the list beside the copies of all who were taken out. A server writes a line of it before it says "this device is
    /// out", so it goes up to the fire.
    pub fn comes_back(&mut self, copy: &Backup) -> Result<Restored, Fault> {
        let at = self.now();
        let beside = out::list(&self.at_the_leader()?.rows)
            .map_err(Fault::at("the list beside the copies"))?;
        let number = numbers::next(at, self.restores)
            .ok_or_else(|| Fault::new("a restore without a number"))?;
        let plan = Plan::read(&copy.rows, number, at).map_err(Fault::at("reading the copy"))?;

        let head = |account: AccountId| -> Result<Head, Fault> {
            let end = copy
                .rows
                .log_end(&account, &LogOf::Team)
                .map_err(Fault::at("reading the end of a log"))?
                .ok_or_else(|| Fault::new("a log without an entry"))?;
            Ok(Head {
                chain: ChainId::team_log(account),
                seq: end.key.seq,
                hash: end.hash,
            })
        };
        let ends = [head(self.account)?, head(NEIGHBOUR)?];
        let operator = Operator::new(1, "eu1")?;
        let key = operator.map_key(1, 1)?;
        let vouched = operator.vouches(&key, Uses::ALL, 0, 1_700_000_000)?;
        let notice = restore(number.get(), at, self.restores.get(), &ends)?;
        let notice = signed_by(notice, &key)?;
        check(
            "the servers read the same table out of the copy as the operator",
            plan.agrees(&notice.record),
        )?;

        let mut rows = copy.rows.clone();
        plan.write(&mut rows, notice.record.signatures.clone())
            .map_err(Fault::at("writing the rows of the new storage"))?;
        out::keep_out(&mut rows, &beside).map_err(Fault::at("whoever was out stays out"))?;
        for server in &mut self.servers {
            server.runs = Runs::Yes;
            server.started = self.truth;
            server.rows = rows.clone();
            server.teams = new_memory();
            server.read = 0;
        }
        self.log.clear();
        self.last = at;
        self.restores = number;
        self.leads(1)?;
        Ok(Restored {
            notice,
            trust: ByTrust(operator.trust(&[vouched])),
        })
    }

    /// Somebody who writes the next entry has read the log of the new storage, and knows the restore.
    pub fn goes_on_with(&mut self, account: &Account) {
        self.team = account.state().clone();
        self.sent = account.log().len();
    }
}
