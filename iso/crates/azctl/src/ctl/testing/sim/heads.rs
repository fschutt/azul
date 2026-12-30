//! Two devices change the same space while the servers cannot reach each other and choose a new leader.
//!
//! ```text
//!  laptop ──► server 1 (leads) ─┐ cut │ server 2 ◄── phone
//!                               └─────┼ server 3
//! ```
//!
//! Both devices know the head 1 and write a head 2. Server 1 takes the one of the laptop into its log and is cut off from the
//! others in the same moment. They choose server 2, and it gets the one of the phone. Then the network is whole again, or it is
//! cut in another place. Whatever happens, one of the two heads counts, the other device hears `conflict` with that head, and
//! nobody ever sees a second head 2.
//!
//! The questions go to the real handlers of a node ([`Verbs`]), one set for each server, and through them to the simulated group
//! ([`super::group`]). A device asks again until it knows what became of its head, as the client does it: an answer that got lost
//! is a question, and "nothing of it was done" is a promise that the simulation checks.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azinit::s3d::control::Looked;
use azinit::s3d::map::Signed;
use azinit::s3d::native::account::{Account, Around, Home, Move};
use azinit::s3d::native::allowed::{by_the_credential, By, May, Said, Seen, Whether};
use azinit::s3d::native::between::{Behind, Body, Broke, Gone, Link, Out, Start};
use azinit::s3d::native::credential::Judge;
use azinit::s3d::native::limits::{Seat as Seated, Turn};
use azinit::s3d::native::mark::Mark;
use azinit::s3d::native::names::{Bucket, Place, Shelf};
use azinit::s3d::native::room::Used;
use azinit::s3d::native::session::Guest;
use azinit::s3d::native::store::{Moves, Standing, Store, TooFast, Way as Direction};
use azinit::s3d::native::verbs::{Rules, Verbs};
use azinit::s3d::placed::{session_open, BodyWritten};
use azinit::s3d::{used_in, NodeError};
use azlin_creds::{
    certify, AppPerms, AppScope, Certificate, CredentialIssuer, GrantClaims, Holder, Scope, Scopes,
    SeedSigner, Signer,
};
use azlin_keys::{ChainSeq, Entropy, EntropyError};
use azlin_known::{Read, Why};
use azlin_proto::contract4::native::RESPONSE_PREFIX_BYTES;
use azlin_proto::control::{Bucket as Row, ControlSnapshot};
use azlin_proto::ingest::chunk_id;
use azlin_proto::node_toml::{AnchorKey, AnchorsToml, IdentityAnchor};
use azlin_proto::raft::{ChunkRef, ListPage, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse};
use azlin_proto::units::{ByteSize, Days, UnixSecs};
use azlin_regbase::{
    sign_hello_proof, AccountId, AnchorSet, ClientVersion, CredentialNonce, DocumentKey, Exporter,
    Features, HelloFrom, KeyEpoch, KeyWindow, LeaderTime, MemberId, MetaGroupId,
    Place as ListPlace, PolicyEpoch, SpaceId,
};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::{hash48, Epoch, RestoreEpoch};
use azlin_wire::body::Body as _;
use azlin_wire::head::Header as _;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::question::{Answer, Answered, Question};
use azlin_wire::refuse::{Conflict, Leader, Lost, Refusal, RetryAfter, WhyWait};
use azlin_wire::values::{CredentialBytes, HeadBytes, List, PublicKey, Signatures};
use azlin_wire::verbs::{
    Caller, Expected, HasMap, HeadGet, HeadGetAnswer, HeadNow, HeadSet, HeadSetAnswer, Hello,
    HelloAnswer, HelloBody, Load, NewHead, Newest, Platform, Proof,
};
use bytes::Bytes;
use futures::{Stream, StreamExt};
use tokio::sync::mpsc;

use super::super::linearizability::{self, Event, Op, Outcome};
use super::group::{Counts, Group, Seat, NOW};
use super::share::{Machine, Setup};
use super::Rng;

const ACCOUNT: AccountId = AccountId::from_bytes([0xa1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);
const HOUR: u64 = 3_600;
/// A device that knows nothing after so long has found a fault.
const KNOWS_AFTER: Duration = Duration::from_secs(120);
/// How long the group has at the end to bring every server to the same state.
const REST: Duration = Duration::from_secs(8);

/// One device: whose it is, and the space that it writes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Person {
    pub(super) account: AccountId,
    pub(super) space: SpaceId,
    pub(super) member: MemberId,
}

/// So many people of one account who write in the same space.
fn together(devices: usize) -> Vec<Person> {
    let person = |number: usize| Person {
        account: ACCOUNT,
        space: SPACE,
        member: MemberId::from_bytes([u8::try_from(number + 1).expect("a few devices"); 16]),
    };
    (0..devices).map(person).collect()
}

/// What one course of events came to.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub seed: u64,
    pub servers: u64,
    /// How many questions the devices asked.
    pub questions: u64,
    /// How many answers did not come, or did not say what happened.
    pub unsure: u64,
    /// How often a server became the leader.
    pub leaders: u64,
    /// How many entries were in the log of a server and were taken out again.
    pub taken_back: u64,
    /// Which device's head counted, when two wrote at the same time.
    pub winner: Option<usize>,
    pub problems: Vec<String>,
    pub story: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{} servers, {} leaders, {} questions, {} without a clear answer, {} entries taken back",
            self.servers, self.leaders, self.questions, self.unsure, self.taken_back
        )
    }
}

// ---- the store of one server ----

/// The bytes of the heads. Each server reaches all of them: how pieces get lost and are made again is in the simulation of the
/// objects, in [`super`].
#[derive(Default)]
struct Disks(Mutex<BTreeMap<[u8; 16], Bytes>>);

/// One server as its handlers see it.
struct Front {
    seat: Seat,
    disks: Arc<Disks>,
    rows: Arc<ControlSnapshot>,
    /// Its places and its disk, and how they are shared out.
    machine: Arc<Machine>,
}

fn row(account: &AccountId) -> Row {
    Row {
        name: account.to_string(),
        block_id: 1,
        quota_bytes: ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: 0,
        deleted_at: None,
        retention_days: Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: Default::default(),
    }
}

impl Front {
    fn signed() -> Read<Arc<Signed>> {
        Read::Known(Arc::new(Signed {
            epoch: 1,
            bytes: Bytes::from_static(b"the map of the simulation"),
        }))
    }
}

impl Store for Front {
    type Seat = Seated;
    type Turn = Turn;

    fn account(&self, bucket: &Bucket) -> Read<Account> {
        let mut rows = self.rows.buckets.iter();
        let Some(row) = rows.find(|row| row.name == bucket.as_str()) else {
            return Read::NotThere;
        };
        let around = Around {
            home: Home::Here,
            moves: Move::No,
            frozen_at: None,
        };
        Read::Known(Account::of(row, around, self.now()))
    }

    async fn look_again(&self) -> Looked {
        Looked::Answered
    }

    fn standing(&self) -> Standing {
        Standing::Works
    }

    async fn may(&self, whether: &Whether) -> Read<May> {
        Read::Known(by_the_credential(whether))
    }

    async fn look<T: Send + 'static>(
        &self,
        _whether: &Whether,
        _rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> Read<Seen<T>> {
        // the lists of the people are not part of this simulation
        Read::NotKnown(Why::NoAnswer)
    }

    async fn catch_up(&self) -> Result<(), NodeError> {
        self.seat.read(|_| ()).await
    }

    async fn leader(&self) -> Leader {
        Leader::Electing
    }

    fn load(&self) -> Load {
        self.machine.load()
    }

    fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(self.seat.group.now())
    }

    fn map(&self) -> Read<Arc<Signed>> {
        Front::signed()
    }

    fn seeds(&self) -> Read<Arc<Signed>> {
        Front::signed()
    }

    fn enter(&self, bucket: &Bucket, moves: Moves) -> Result<Self::Seat, TooFast> {
        self.machine.enter(bucket, moves)
    }

    fn charge(&self, bucket: &Bucket, bytes: ByteSize) {
        self.machine.charge(bucket, bytes);
    }

    async fn turn(&self, bucket: &Bucket, way: Direction) -> Option<Turn> {
        self.machine.turn(bucket, way).await
    }

    async fn used(&self, bucket: &Bucket) -> Result<Used, NodeError> {
        let rows = Arc::clone(&self.rows);
        let bucket = bucket.as_str().to_string();
        let used = self
            .seat
            .read(move |db| used_in(db, &rows, &bucket))
            .await?;
        used.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn row(&self, place: &Place) -> Result<Option<ObjectMeta>, NodeError> {
        let (bucket, key) = (place.bucket().as_str().to_string(), place.key().to_string());
        let row = self
            .seat
            .read(move |db| db.object(&bucket, &key, false))
            .await?;
        row.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn page(
        &self,
        shelf: &Shelf,
        after: Option<&str>,
        most: u32,
    ) -> Result<ListPage, NodeError> {
        let (bucket, prefix) = (
            shelf.bucket().as_str().to_string(),
            shelf.prefix().to_string(),
        );
        let after = after.map(str::to_string);
        let page = self
            .seat
            .read(move |db| db.list(&bucket, &prefix, None, after.as_deref(), most))
            .await?;
        page.map_err(|why| NodeError::Internal(why.to_string()))
    }

    /// Opens a session, as the node does it, and puts the bytes on the disks.
    async fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> Result<BodyWritten, NodeError>
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send,
    {
        let group = &self.seat.group;
        let (session, nonce) = (group.id(), [group.id(), group.id()].concat());
        let nonce: [u8; 32] = nonce.try_into().expect("32 bytes");
        let size = ByteSize::new(length);
        let open = session_open(
            bucket.as_str(),
            None,
            Some(length),
            size,
            quota,
            session,
            nonce,
        );
        match self.seat.propose(open).await? {
            RaftResponse::Ok => {}
            RaftResponse::QuotaExceeded => return Err(NodeError::QuotaExceeded),
            other => return Err(NodeError::Internal(format!("a session: {other:?}"))),
        }
        let pieces = body.collect::<Vec<_>>().await;
        let bytes = pieces
            .into_iter()
            .collect::<Result<Vec<Bytes>, _>>()?
            .concat();
        self.machine.disk(bucket).await?;
        let len = u32::try_from(bytes.len()).map_err(|_| NodeError::TooLarge)?;
        let chunk = ChunkRef {
            id: chunk_id(&nonce, 0, 0),
            len,
            piece_len: len,
            rot: 0,
            pieces: Vec::new(),
            blake3: *blake3::hash(&bytes).as_bytes(),
            epoch: 1,
        };
        self.disks
            .0
            .lock()
            .expect("the disks")
            .insert(chunk.id, Bytes::from(bytes));
        Ok(BodyWritten {
            chunks: vec![chunk],
            md5: String::new(),
            sha256: String::new(),
            size,
            session: Some(session),
            receipts: Vec::new(),
            quota,
        })
    }

    async fn propose(&self, _by: By, request: RaftRequest) -> Result<Said, NodeError> {
        self.seat.propose(request).await.map(Said::Done)
    }

    async fn forget(&self, written: &BodyWritten) {
        if let Some(session) = written.session {
            // what cannot be ended now ends by itself after some days, as in the node
            let _ = self
                .seat
                .propose(RaftRequest::SessionAbort { session, at: 0 })
                .await;
        }
    }

    fn bytes(
        &self,
        _place: &Place,
        object: &ObjectMeta,
        from: u64,
        to: u64,
    ) -> mpsc::Receiver<Result<Bytes, NodeError>> {
        let (send, receive) = mpsc::channel(1);
        let disks = self.disks.0.lock().expect("the disks");
        let whole = object
            .chunks
            .iter()
            .map(|chunk| disks.get(&chunk.id).cloned());
        let part = whole.collect::<Option<Vec<Bytes>>>().and_then(|whole| {
            let (from, to) = (usize::try_from(from).ok()?, usize::try_from(to).ok()?);
            whole.concat().get(from..to).map(Bytes::copy_from_slice)
        });
        // the channel is new and has room for one
        let _ = send.try_send(part.ok_or(NodeError::PieceMissing));
        receive
    }
}

// ---- the devices ----

/// Random bytes that come from the seed.
struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out {
            *byte = u8::try_from(self.0.below(256)).unwrap_or(0);
        }
        Ok(())
    }
}

/// Who signs the credentials.
struct Authority {
    signer: SeedSigner,
    certificate: Certificate,
    anchors: AnchorSet,
}

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

impl Authority {
    fn new(drawn: &mut Drawn) -> Authority {
        let identity = SeedSigner::generate(drawn).expect("a key");
        let signer = SeedSigner::generate(drawn).expect("a key");
        let (group, from) = (MetaGroupId::new(0), at(NOW - HOUR));
        let until = at(NOW + 48 * HOUR);
        let certificate = certify(
            &identity,
            group,
            KeyEpoch::new(1),
            signer.public(),
            from,
            until,
            drawn,
        );
        let window = KeyWindow {
            public: identity.public(),
            not_before: from,
            not_after: None,
            revoked_from: None,
        };
        Authority {
            signer,
            certificate: certificate.expect("a certificate"),
            anchors: AnchorSet {
                identity: vec![(group, window)],
                ..AnchorSet::empty()
            },
        }
    }

    /// What a server has in its node.toml.
    fn judge(&self) -> Judge {
        let identity = self
            .anchors
            .identity
            .iter()
            .map(|(group, window)| IdentityAnchor {
                group: group.get(),
                key: AnchorKey::new(window.public.to_bytes()).expect("a public key"),
                from: UnixSecs::new(i64::try_from(window.not_before.as_secs()).expect("a time")),
                until: None,
            });
        let anchors = AnchorsToml {
            identity: identity.collect(),
            ..AnchorsToml::default()
        };
        Judge::new(&anchors).expect("the keys of the simulation")
    }

    /// Somebody who may read and write in the space, and his `hello` on the connection with this exporter.
    fn hello(&self, person: &Person, exporter: [u8; 64], drawn: &mut Drawn) -> HelloBody {
        let Person {
            account,
            space,
            member,
        } = *person;
        let key = DocumentKey::generate(drawn).expect("a key");
        let scope = Scope::App(AppScope {
            space,
            perms: AppPerms::READ.union(AppPerms::WRITE),
        });
        let claims = GrantClaims {
            account,
            member,
            device: None,
            family: None,
            policy_epoch: PolicyEpoch::ZERO,
            scopes: Some(Scopes::new(vec![scope]).expect("one scope")),
            issued_at: at(NOW),
            expires_at: at(NOW + HOUR),
            nonce: CredentialNonce::from_bytes([9; 16]),
            sso: None,
            holder: Holder::Key(key.public().id()),
            hardware: None,
            place: ListPlace {
                seq: ChainSeq::MIN,
                hash: hash48("azctl simulation, a team log", &[account.as_bytes()]),
                restores: RestoreEpoch::ZERO,
            },
        };
        let certificate = self.certificate.clone();
        let issuer =
            CredentialIssuer::new(&self.signer, certificate, &self.anchors, at(NOW), drawn)
                .expect("an issuer");
        let credential = issuer.issue(claims, drawn).expect("a credential");
        let from = HelloFrom::App(member);
        let proof = sign_hello_proof(
            &from,
            &account,
            &Exporter::from_bytes(exporter),
            &key,
            drawn,
        )
        .expect("a proof");
        HelloBody {
            credential: CredentialBytes::new(credential.encode().expect("a credential"))
                .expect("its length"),
            proof: Proof::Key {
                public: PublicKey::new(proof.public.to_bytes()).expect("its length"),
                signatures: Signatures::new(proof.signature.as_bytes().to_vec())
                    .expect("its length"),
            },
        }
    }
}

/// The body of a question.
struct Given(Bytes);

impl Body for Given {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        let most = most.min(self.0.len());
        Ok((most > 0).then(|| self.0.split_to(most)))
    }
}

/// An answer. It counts only when it came to its end.
#[derive(Default)]
struct Got {
    start: Option<Start>,
    body: Vec<u8>,
    whole: bool,
}

impl Out for Got {
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        self.start = Some(start);
        Ok(())
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        self.body.extend_from_slice(&piece);
        Ok(())
    }

    fn end(&mut self) -> Result<(), Gone> {
        self.whole = true;
        Ok(())
    }
}

/// What a device hears.
pub(super) enum Heard<A> {
    Done(A, Vec<u8>),
    Refused(Refusal, Vec<u8>),
    /// The answer got lost.
    Lost,
}

/// A head, as a device knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Known {
    number: HeadNumber,
    hash: HeadHash,
    value: Vec<u8>,
}

impl Known {
    /// The head that a server has just taken.
    pub(super) fn of(answer: &HeadSetAnswer, value: Vec<u8>) -> Known {
        Known {
            number: answer.number,
            hash: answer.hash,
            value,
        }
    }

    fn expected(known: Option<&Known>) -> Expected {
        match known {
            None => Expected::Never,
            Some(known) => Expected::Head {
                number: known.number,
                hash: known.hash,
            },
        }
    }
}

/// What a device knows about a head after one question.
pub(super) enum Wrote {
    Counts(Known),
    /// The head of another device is there.
    Other(Known),
    /// The server says that nothing of the question was done.
    NotDone,
    Unsure,
}

/// The question that puts a new head after the one that a device knows.
pub(super) fn new_head(
    person: &Person,
    on: Option<&Known>,
    value: &[u8],
) -> Result<(HeadSet, Vec<u8>), String> {
    let ask = HeadSet {
        space: person.space,
        expected: Known::expected(on),
        key_epoch: Epoch::new(1).expect("an epoch"),
    };
    let body = NewHead {
        entry: HeadBytes::new(value.to_vec()).expect("a short value"),
        needs: List::new(Vec::new()).expect("an empty list"),
        freed: List::new(Vec::new()).expect("an empty list"),
    };
    let body = body.write().map_err(|why| format!("a new head: {why:?}"))?;
    Ok((ask, body))
}

/// The servers, with a device or two.
pub(super) struct Site {
    pub(super) group: Arc<Group>,
    servers: Vec<Verbs<Front>>,
    pub(super) people: Vec<Person>,
    devices: Vec<Guest>,
    questions: Mutex<(u64, u64)>,
}

impl Site {
    /// Servers that have a leader, and devices that have shown their credentials.
    pub(super) async fn open(
        servers: u64,
        people: Vec<Person>,
        seed: u64,
        counts: Counts,
        setup: Setup,
    ) -> Result<Site, String> {
        let accounts: BTreeMap<String, Row> = people
            .iter()
            .map(|person| (person.account.to_string(), row(&person.account)))
            .collect();
        let rows = ControlSnapshot {
            buckets: accounts.into_values().collect(),
            ..ControlSnapshot::default()
        };
        let group = Group::new(servers, seed, counts, rows.buckets.clone());
        tokio::spawn(Arc::clone(&group).live());
        let mut drawn = Drawn(Rng(seed
            .wrapping_add(0x5eed)
            .wrapping_mul(0x2545_f491_4f6c_dd1d)
            | 1));
        let authority = Authority::new(&mut drawn);
        let disks = Arc::new(Disks::default());
        let rows = Arc::new(rows);
        let front = |me| Front {
            seat: Seat {
                group: Arc::clone(&group),
                me,
            },
            disks: Arc::clone(&disks),
            rows: Arc::clone(&rows),
            machine: Machine::start(setup),
        };
        let servers =
            (1..=servers).map(|me| Verbs::new(front(me), authority.judge(), Rules::STANDARD));
        let mut site = Site {
            servers: servers.collect(),
            group: Arc::clone(&group),
            people,
            devices: Vec::new(),
            questions: Mutex::new((0, 0)),
        };
        while group.leads_now().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        for number in 0..site.people.len() {
            let mut exporter = [0; 64];
            drawn.fill(&mut exporter).expect("bytes from the seed");
            // one connection stands for the one to each server: the credential is good at all of them
            let guest = site.servers[0].enter(Link { exporter });
            let shown = authority
                .hello(&site.people[number], exporter, &mut drawn)
                .encode()
                .expect("a body");
            site.devices.push(guest);
            let hello = Hello {
                client: ClientVersion::new(1, 0, 0),
                platform: Platform::Linux,
                features: Features::empty(),
                map: HasMap::Never,
                caller: Caller::Known,
            };
            match site.ask::<HelloAnswer>(number, 1, hello, shown).await? {
                Heard::Done(_, _) => {}
                Heard::Refused(why, _) => return Err(format!("a device may not come in: {why:?}")),
                Heard::Lost => return Err("the answer to a hello got lost".to_string()),
            }
        }
        Ok(site)
    }

    /// Asks one server. Its answer can get lost.
    pub(super) async fn ask<A: Answer>(
        &self,
        device: usize,
        server: u64,
        question: impl Into<Question>,
        body: Vec<u8>,
    ) -> Result<Heard<A>, String> {
        self.questions.lock().expect("a number").0 += 1;
        self.travels().await;
        let (mut body, mut got) = (Given(Bytes::from(body)), Got::default());
        let verbs = &self.servers[usize::try_from(server - 1).expect("a server")];
        verbs
            .answer(&self.devices[device], question.into(), &mut body, &mut got)
            .await;
        self.travels().await;
        if self.group.swallows() {
            return Ok(Heard::Lost);
        }
        let start = got
            .start
            .filter(|_| got.whole)
            .ok_or("a server gave no answer")?;
        let answer = Answered::<A>::decode(start.status, &start.bytes[RESPONSE_PREFIX_BYTES..]);
        let answer = answer.map_err(|why| format!("an answer that cannot be read: {why:?}"))?;
        Ok(match answer.to_check() {
            Answered::Done(answer) => Heard::Done(answer, got.body),
            Answered::Refused(refusal) => Heard::Refused(refusal, got.body),
        })
    }

    async fn travels(&self) {
        let long = 1 + self.group.below(20);
        tokio::time::sleep(Duration::from_millis(long)).await;
    }

    fn unsure(&self) {
        self.questions.lock().expect("a number").1 += 1;
    }

    pub(super) fn any_server(&self) -> u64 {
        1 + self.group.below(self.group.size())
    }

    /// The head that is there. `None`: the server cannot tell now.
    async fn read(&self, device: usize, server: u64) -> Result<Option<Option<Known>>, String> {
        let ask = HeadGet {
            space: self.people[device].space,
            newest: Newest::Never,
        };
        let (answer, value) = match self
            .ask::<HeadGetAnswer>(device, server, ask, Vec::new())
            .await?
        {
            Heard::Done(answer, value) => (answer, value),
            Heard::Refused(Refusal::RetryAfter(_), _) | Heard::Lost => {
                self.unsure();
                return Ok(None);
            }
            Heard::Refused(other, _) => return Err(format!("a head cannot be read: {other:?}")),
        };
        Ok(Some(match answer.head {
            HeadNow::Never { .. } => None,
            HeadNow::At { number, hash, .. } => Some(Known {
                number,
                hash,
                value,
            }),
        }))
    }

    pub(super) async fn write(
        &self,
        device: usize,
        server: u64,
        on: Option<&Known>,
        value: &[u8],
    ) -> Result<Wrote, String> {
        let (ask, body) = new_head(&self.people[device], on, value)?;
        let heard = self.ask::<HeadSetAnswer>(device, server, ask, body).await?;
        let (refusal, there) = match heard {
            Heard::Done(answer, _) => {
                return Ok(Wrote::Counts(Known::of(&answer, value.to_vec())));
            }
            Heard::Lost => {
                self.unsure();
                return Ok(Wrote::Unsure);
            }
            Heard::Refused(refusal, there) => (refusal, there),
        };
        match refusal {
            Refusal::Conflict(Conflict {
                with:
                    Lost::Head {
                        head: HeadNow::At { number, hash, .. },
                    },
            }) => {
                let known = Known {
                    number,
                    hash,
                    value: there,
                };
                Ok(if known.value == value {
                    Wrote::Counts(known)
                } else {
                    Wrote::Other(known)
                })
            }
            Refusal::RetryAfter(RetryAfter {
                why: WhyWait::TooFew,
                ..
            }) => Ok(Wrote::NotDone),
            Refusal::RetryAfter(RetryAfter {
                why: WhyWait::Node, ..
            }) => {
                self.unsure();
                Ok(Wrote::Unsure)
            }
            other => Err(format!("a new head was refused: {other:?}")),
        }
    }

    /// Asks again until it is known what became of the head.
    async fn write_until_known(
        &self,
        device: usize,
        mut server: u64,
        on: &Known,
        value: &[u8],
    ) -> Result<Wrote, String> {
        let end = tokio::time::Instant::now() + KNOWS_AFTER;
        while tokio::time::Instant::now() < end {
            match self.write(device, server, Some(on), value).await? {
                Wrote::Counts(known) => {
                    self.group.note(&format!(
                        "device {device} hears from server {server}: it counts"
                    ));
                    return Ok(Wrote::Counts(known));
                }
                Wrote::Other(known) => {
                    self.group.note(&format!(
                        "device {device} hears from server {server}: conflict"
                    ));
                    return Ok(Wrote::Other(known));
                }
                Wrote::NotDone => {
                    self.group.note(&format!(
                        "device {device} hears from server {server}: not done"
                    ));
                }
                Wrote::Unsure => {
                    self.group.note(&format!(
                        "device {device} hears from server {server}: not known"
                    ));
                }
            }
            tokio::time::sleep(Duration::from_millis(500 + self.group.below(1_000))).await;
            if self.group.below(2) == 0 {
                server = self.any_server();
            }
        }
        Err(format!(
            "device {device} does not know after {KNOWS_AFTER:?} what became of its head"
        ))
    }

    /// A part of the network with the leader in it that is too small to choose one of its own.
    fn small_part_with(&self, leader: u64) -> Vec<u64> {
        let size = self.group.size();
        let mut others = self.group.below((size - 1) / 2);
        let mut parts = vec![0; usize::try_from(size).expect("a few servers")];
        parts[usize::try_from(leader - 1).expect("a server")] = 1;
        while others > 0 {
            let one = usize::try_from(self.group.below(size)).expect("a server");
            if parts[one] == 0 {
                parts[one] = 1;
                others -= 1;
            }
        }
        parts
    }

    async fn until_another_leads(&self, than: u64) {
        for _ in 0..2_000 {
            if self.group.leads_now().is_some_and(|leader| leader != than) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The end of every course: the network is whole, each server says the same, and no number was given to two heads.
    async fn agrees(&self) -> Result<Option<Known>, String> {
        self.group.whole();
        tokio::time::sleep(REST).await;
        let mut all = Vec::new();
        for server in 1..=self.group.size() {
            let read = self.read(0, server).await?;
            all.push(
                read.ok_or_else(|| format!("server {server} reads no head although all is well"))?,
            );
        }
        if all.windows(2).any(|two| two[0] != two[1]) {
            return Err(format!("the servers do not say the same: {all:?}"));
        }
        let place = Place::head(&ACCOUNT, &SPACE);
        let versions = |server| {
            let (bucket, key) = (place.bucket().as_str(), place.key());
            self.group
                .has(server, |db| db.versions(bucket, key))
                .map_err(|why| why.to_string())
        };
        let first = versions(1)?;
        for server in 2..=self.group.size() {
            if versions(server)? != first {
                return Err(format!(
                    "server {server} has other versions of the head than server 1"
                ));
            }
        }
        let numbers = first
            .iter()
            .map(|version| match Mark::parse(&version.etag) {
                Some(Mark::Head { number, .. }) => Ok(number.get()),
                Some(Mark::Pack { .. }) | None => {
                    Err(format!("no mark of a head: {}", version.etag))
                }
            });
        let mut numbers = numbers.collect::<Result<Vec<u64>, String>>()?;
        numbers.sort_unstable();
        let last = numbers.len() as u64;
        if !numbers.iter().copied().eq(1..=last) {
            return Err(format!("the heads have the numbers {numbers:?}"));
        }
        let head = all.pop().flatten();
        if head.as_ref().map_or(0, |head| head.number.get()) != last {
            return Err(format!(
                "{last} heads were written, and the newest is {head:?}"
            ));
        }
        Ok(head)
    }

    pub(super) fn report(&self, seed: u64, problems: Vec<String>) -> Report {
        let (questions, unsure) = *self.questions.lock().expect("a number");
        let problems = [self.group.problems(), problems].concat();
        Report {
            seed,
            servers: self.group.size(),
            questions,
            unsure,
            leaders: self.group.leaders(),
            taken_back: self.group.taken_back(),
            winner: None,
            problems,
            story: self.group.story(),
        }
    }
}

// ---- the courses ----

/// What a device writes. Nobody else writes the same bytes.
pub(super) fn value(device: usize, turn: u64) -> Vec<u8> {
    format!("the head that device {device} wrote as its number {turn}").into_bytes()
}

/// One course on a clock and a thread of its own.
pub(super) fn runs<T>(course: impl std::future::Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    runtime.block_on(course)
}

/// Both courses of a seed, for the suite.
pub(super) fn run(seed: u64) -> Vec<(&'static str, Report)> {
    vec![
        ("two devices", two_devices(seed, Counts::WithMostOfAll)),
        ("many heads", many_heads(seed, Counts::WithMostOfAll)),
    ]
}

/// Two devices write the head 2 while the network is cut and another server becomes the leader.
fn two_devices(seed: u64, counts: Counts) -> Report {
    runs(async {
        let servers = 3 + 2 * (seed % 2);
        match Site::open(servers, together(2), seed, counts, Setup::PLENTY).await {
            Ok(site) => match both_write(&site).await {
                Ok(winner) => Report {
                    winner: Some(winner),
                    ..site.report(seed, Vec::new())
                },
                Err(why) => site.report(seed, vec![why]),
            },
            Err(why) => Report {
                seed,
                servers,
                problems: vec![why],
                ..Report::default()
            },
        }
    })
}

/// Who won. An error is a fault of the servers.
async fn both_write(site: &Site) -> Result<usize, String> {
    let group = &site.group;
    let first = value(0, 1);
    let Wrote::Counts(base) = site.write(0, site.any_server(), None, &first).await? else {
        return Err("the first head does not count although all is well".to_string());
    };
    let old = group.leads_now().ok_or("nobody leads")?;
    let cut = site.small_part_with(old);
    let after_the_change = group.below(2) == 0;
    if group.below(3) == 0 {
        group.noise(Duration::from_secs(2));
    }
    let laptop = async {
        tokio::time::sleep(Duration::from_millis(group.below(40))).await;
        // half of them ask the server that is about to lose its place
        let server = if group.below(2) == 0 {
            old
        } else {
            site.any_server()
        };
        site.write_until_known(0, server, &base, &value(0, 2)).await
    };
    let phone = async {
        if after_the_change {
            site.until_another_leads(old).await;
        } else {
            tokio::time::sleep(Duration::from_millis(group.below(120))).await;
        }
        site.write_until_known(1, site.any_server(), &base, &value(1, 2))
            .await
    };
    let network = async {
        // a head needs about 200 milliseconds from its question to its answer
        tokio::time::sleep(Duration::from_millis(group.below(300))).await;
        group.cut(cut);
        site.until_another_leads(old).await;
        tokio::time::sleep(Duration::from_millis(group.below(4_000))).await;
        if group.below(2) == 0 {
            // the new leader loses its place as well, and whoever was cut off first can lead now
            if let Some(leader) = group.leads_now() {
                let parts = site.small_part_with(leader);
                group.cut(parts);
                tokio::time::sleep(Duration::from_millis(500 + group.below(4_000))).await;
            }
        }
        group.whole();
    };
    let (laptop, phone, ()) = tokio::join!(laptop, phone, network);
    let (winner, mine, told) = match (laptop?, phone?) {
        (Wrote::Counts(mine), Wrote::Other(told)) => (0, mine, told),
        (Wrote::Other(told), Wrote::Counts(mine)) => (1, mine, told),
        (Wrote::Counts(_), Wrote::Counts(_)) => {
            return Err("both devices were told that their head counts".to_string())
        }
        (Wrote::Other(one), Wrote::Other(two)) => {
            return Err(format!(
                "no head counts: one device was told of {one:?}, the other of {two:?}"
            ));
        }
        (Wrote::NotDone | Wrote::Unsure, _) | (_, Wrote::NotDone | Wrote::Unsure) => {
            return Err("a device gave up".to_string());
        }
    };
    if told != mine {
        return Err(format!(
            "the conflict carries {told:?}, and {mine:?} counts"
        ));
    }
    if mine.number.get() != 2 {
        return Err(format!(
            "the head after the first has the number {}",
            mine.number.get()
        ));
    }
    match site.agrees().await? {
        Some(head) if head == mine => Ok(winner),
        head => Err(format!(
            "{mine:?} counts, and at the end the servers say {head:?}"
        )),
    }
}

/// Three devices write as fast as they can while the network changes for twenty seconds. What they saw has to fit to one order of
/// their writes. An answer "nothing was done" is taken at its word: that write has no place in the order.
fn many_heads(seed: u64, counts: Counts) -> Report {
    const DEVICES: usize = 3;
    const TURNS: u64 = 12;
    runs(async {
        let servers = 3 + 2 * (seed % 2);
        let people = together(DEVICES);
        let site = match Site::open(servers, people, seed, counts, Setup::PLENTY).await {
            Ok(site) => site,
            Err(why) => {
                return Report {
                    seed,
                    servers,
                    problems: vec![why],
                    ..Report::default()
                }
            }
        };
        let seen = Mutex::new(Vec::new());
        let devices = (0..DEVICES).map(|device| works(&site, device, TURNS, &seen));
        let (worked, ()) = tokio::join!(futures::future::join_all(devices), storms(&site));
        let mut problems: Vec<String> = worked.into_iter().filter_map(Result::err).collect();
        match site.agrees().await {
            Ok(head) => {
                let now = u128::from(site.group.time());
                let read = Outcome::Ok(head.map(|head| tag(&head.value)));
                seen.lock()
                    .expect("the history")
                    .push(event(0, Op::Read, now, now + 1, read));
            }
            Err(why) => problems.push(why),
        }
        let seen = seen.into_inner().expect("the history");
        if let Err(why) = linearizability::check(&seen, None) {
            problems.push(why);
        }
        site.report(seed, problems)
    })
}

fn tag(value: &[u8]) -> String {
    String::from_utf8_lossy(value).into_owned()
}

fn event(client: usize, op: Op, start: u128, end: u128, outcome: Outcome) -> Event {
    let etag = match (&op, &outcome) {
        (Op::Cas { value, .. }, _) => Some(value.clone()),
        (Op::Read, _) => None,
    };
    Event {
        client,
        op,
        start,
        end,
        outcome,
        etag,
    }
}

async fn works(
    site: &Site,
    device: usize,
    turns: u64,
    seen: &Mutex<Vec<Event>>,
) -> Result<(), String> {
    let group = &site.group;
    let write_down = |event| seen.lock().expect("the history").push(event);
    for turn in 1..=turns {
        tokio::time::sleep(Duration::from_millis(group.below(1_500))).await;
        let start = u128::from(group.time());
        let Some(base) = site.read(device, site.any_server()).await? else {
            continue;
        };
        let read = Outcome::Ok(base.as_ref().map(|head| tag(&head.value)));
        write_down(event(
            device,
            Op::Read,
            start,
            u128::from(group.time()),
            read,
        ));
        let value = value(device, turn);
        let cas = Op::Cas {
            expect: base.as_ref().map(|head| tag(&head.value)),
            value: tag(&value),
        };
        let start = u128::from(group.time());
        let wrote = site
            .write(device, site.any_server(), base.as_ref(), &value)
            .await?;
        let end = u128::from(group.time());
        match wrote {
            Wrote::Counts(_) => write_down(event(
                device,
                cas,
                start,
                end,
                Outcome::Ok(Some(tag(&value))),
            )),
            Wrote::Other(there) => {
                write_down(event(device, cas, start, end, Outcome::Failed));
                write_down(event(
                    device,
                    Op::Read,
                    start,
                    end,
                    Outcome::Ok(Some(tag(&there.value))),
                ));
            }
            Wrote::Unsure => write_down(event(device, cas, start, end, Outcome::Unknown)),
            Wrote::NotDone => {
                group.note(&format!("device {device}, turn {turn}: nothing was done"))
            }
        }
    }
    Ok(())
}

/// Twenty seconds in which the network is cut in some place, is whole again, and loses answers.
async fn storms(site: &Site) {
    let group = &site.group;
    while group.time() < 20_000 {
        tokio::time::sleep(Duration::from_millis(300 + group.below(2_000))).await;
        match group.below(5) {
            0 => group.noise(Duration::from_secs(1)),
            1 | 2 => group.whole(),
            3 => {
                if let Some(leader) = group.leads_now() {
                    let parts = site.small_part_with(leader);
                    group.cut(parts);
                }
            }
            _ => {
                let parts = (0..group.size()).map(|_| group.below(2)).collect();
                group.cut(parts);
            }
        }
    }
    group.whole();
}

#[cfg(test)]
#[path = "heads_test.rs"]
mod tests;
