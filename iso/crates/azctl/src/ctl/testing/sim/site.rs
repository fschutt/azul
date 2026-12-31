//! Some servers and the devices that ask them, for the simulations of what a device sees ([`super::names`], [`super::share`]).
//!
//! ```text
//!  a device ──► Site::ask ──► Verbs ──► Front ──► Seat ──► the simulated group (super::group)
//!                             (real)      └─────► Machine: the places and the disk (super::share)
//! ```
//!
//! The questions go to the real handlers of a node ([`Verbs`]), one set for each server, with real credentials, and through them to
//! the simulated group. The way there and back takes some milliseconds, and an answer can get lost.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azinit::s3d::feed::rows::{Page, Round, Since, Wanted as NewsOf};
use azinit::s3d::feed::source::{Coming, Source};
use azinit::s3d::feed::{Feed, Room};
use azinit::s3d::map::Signed;
use azinit::s3d::meta::registry::account::in_the_state;
use azinit::s3d::meta::registry::issue::{AskedRefresh, Refreshed};
use azinit::s3d::meta::registry::member::{AskedPaper, Paper};
use azinit::s3d::meta::registry::row::RowSays;
use azinit::s3d::meta::registry::visitors::{AskedVisit, Visited};
use azinit::s3d::native::account::Account;
use azinit::s3d::native::allowed::{Asker, By, May, Reach, Right, Said, Seen, Whether, Yes};
use azinit::s3d::native::answer::Ended;
use azinit::s3d::native::between::{Behind, Body, Broke, ComesFrom, Gone, Link, Out, Start};
use azinit::s3d::native::credential::Judge;
use azinit::s3d::native::limits::{Fair, Seat as Seated, Share, Turn};
use azinit::s3d::native::listed::{page, Row as ListedRow};
use azinit::s3d::native::names::{where_lies, Bucket, Place, Shelf};
use azinit::s3d::native::on_disks::OnDisks;
use azinit::s3d::native::operator::Desks;
use azinit::s3d::native::pay::Prices;
use azinit::s3d::native::session::Guest;
use azinit::s3d::native::store::{Moves, Standing, Store, TooFast, Way as Direction};
use azinit::s3d::native::verbs::{Rules, Verbs};
use azinit::s3d::placed::{session_open, BodyWritten};
use azinit::s3d::raft::OwnCopy;
use azinit::s3d::stored::{Stored, Wanted};
use azinit::s3d::NodeError;
use azlin_chain::{
    Signed as SignedPaper, SignedEnds, SpaceHead, TeamHead, TimeAnswer, TimeQuestion,
};
use azlin_content::pack::{pack_id, pack_name, PackHeader};
use azlin_content::units::PackLen;
use azlin_content::PackClass;
use azlin_creds::{
    certify, AppPerms, AppScope, Certificate, CredentialIssuer, GrantClaims, Holder, Scope,
    ScopedOp, Scopes, SeedSigner, Signer,
};
use azlin_keys::{ChainSeq, Entropy, EntropyError};
use azlin_known::{Read, Why};
use azlin_proto::contract4::native::RESPONSE_PREFIX_BYTES;
use azlin_proto::ingest::chunk_id;
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::raft::{ChunkRef, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{
    sign_hello_proof, AccountId, AccountKind, AnchorSet, AnchorsFrom, ClientVersion,
    CredentialNonce, DocumentKey, Exporter, Features, HelloFrom, KeyEpoch, KeyWindow, LeaderTime,
    MapEpoch, MapHash, MapMark, MemberId, MetaGroupId, Place as ListPlace, PolicyEpoch, RegionSet,
    SignerId, SpaceId,
};
use azlin_registry::check::{Places, SignedWith};
use azlin_registry::dispatch::Checks;
use azlin_registry::keys::KeyStanding;
use azlin_registry::policy::{
    AccountPolicy, AuditLevel, DeviceApproval, ExternalSharing, PolicyCore, PolicyRest,
};
use azlin_registry::rows::{AccountDoor, AccountRow, AccountState, Holds};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::{hash48, ByteCount, Epoch, RestoreEpoch, Span};
use azlin_wire::head::Header as _;
use azlin_wire::ids::{HeadNumber, NodeId, ObjectClass, ObjectName, UploadId};
use azlin_wire::question::{Answer, Answered, Question};
use azlin_wire::refuse::{Leader, Refusal};
use azlin_wire::values::{
    CredentialBytes, List, ObjectLength, PublicKey, Setting, ShardPlace, Signatures,
};
use azlin_wire::verbs::{
    Caller, HasMap, Hello, HelloAnswer, HelloBody, Load, MayLose, ObjectHealth, PackCancel,
    PackCancelAnswer, PackCommit, PackCommitAnswer, PackPut, PackPutAnswer, PackReceipt, Pieces,
    Platform, Proof, ReceiptText, WhichObjects,
};
use bytes::Bytes;
use futures::{Stream, StreamExt};
use tokio::sync::mpsc;

use super::group::{Counts, Group, Seat, NOW};
use super::share::{Machine, Setup};
use super::Rng;

const HOUR: u64 = 3_600;

/// One device: whose it is, and the space that it writes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Person {
    pub(super) account: AccountId,
    pub(super) space: SpaceId,
    pub(super) member: MemberId,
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
    /// Which device got the name, when two wanted it at the same time.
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

/// The bytes of the objects. Each server reaches all of them: how pieces get lost and are made again is in the simulation of the
/// objects, in [`super`].
#[derive(Default)]
struct Disks(Mutex<BTreeMap<[u8; 16], Bytes>>);

/// One server as its handlers see it.
struct Front {
    seat: Seat,
    disks: Arc<Disks>,
    /// Its places and its disk, and how they are shared out.
    machine: Arc<Machine>,
    feed: Arc<Feed>,
    key: Arc<GroupKey>,
}

/// No device of these simulations asks to `watch`, so the feed has nowhere to read.
struct NoNews;

fn no_news<T: Send + 'static>() -> Coming<T> {
    let why = "nobody watches in this simulation".to_string();
    Box::pin(std::future::ready(Err(NodeError::Unavailable(why))))
}

impl Source for NoNews {
    fn copy(&self) -> OwnCopy {
        OwnCopy::NotKnown
    }

    fn round(&self, _since: Since) -> Coming<Round> {
        no_news()
    }

    fn pages(&self, _wanted: Vec<NewsOf>) -> Coming<Vec<Page>> {
        no_news()
    }

    fn heads(
        &self,
        _spaces: Vec<(AccountId, SpaceId)>,
    ) -> Coming<Vec<(SpaceId, Option<HeadNumber>)>> {
        no_news()
    }
}

/// An account that is paid for 1 GiB.
fn row(account: &AccountId) -> AccountRow {
    let core = PolicyCore {
        credential_ttl: Span::hours(12),
        device_approval: DeviceApproval::SelfOnly,
        max_devices_per_member: 10,
        managed_default: false,
        sso_required: false,
        sso_max_age: None,
        escrow_open_wait: Span::hours(72),
        audit_level: AuditLevel::None,
        admin_quorum: 1,
        browser_devices: true,
        external_sharing: ExternalSharing::Allowed,
    };
    let rest = PolicyRest::empty();
    AccountRow {
        account: *account,
        kind: AccountKind::Personal,
        meta_group: MetaGroupId::FIRST,
        region: None,
        state: AccountState::Writable,
        holds: Holds::empty(),
        ban_until: None,
        links_disabled: false,
        door: AccountDoor::Open,
        opaque_setup: None,
        entitlement: None,
        entitlement_version: 0,
        period_until: None,
        quota: ByteCount::gib(1),
        held: None,
        seats: 1,
        retention: Span::days(14),
        regions_allowed: RegionSet::empty(),
        features: Features::empty(),
        operator_seq: 0,
        step_due: None,
        policy: AccountPolicy { core, rest },
        policy_epoch: PolicyEpoch::ZERO,
        genesis_hash: None,
        audit_pub: None,
        escrow_pub: None,
        min_client: None,
    }
}

const MAP: &str = "the map of the simulation";

/// The map that the servers and the devices have.
fn map() -> MapMark {
    MapMark::new(MapEpoch::FIRST, MapHash::of(MAP)).expect("the mark of a map")
}

/// What a device may. The lists of the people are not part of this simulation: each device has the credential of an app that names
/// its space, so the credential says all of it.
fn may(whether: &Whether) -> May {
    let known = match &whether.asker {
        Asker::Known(known) => known,
        Asker::Stranger | Asker::OtherNode => return May::Never,
    };
    let yes = May::Yes(Yes {
        owner: Some(known.who.account),
        space: whether.about.space(),
        places: Places::default(),
    });
    let need = match whether.right {
        Right::Read | Right::Open => AppPerms::READ,
        Right::Change | Right::Append => AppPerms::READ.union(AppPerms::WRITE),
        // the list of the uploads says who began one
        Right::OwnUpload => return yes,
        Right::Anybody
        | Right::Own
        | Right::Member
        | Right::Drop
        | Right::Manage
        | Right::Signed
        | Right::OtherNode
        | Right::Service
        | Right::Joining
        | Right::Recovering => return May::Smaller,
    };
    match (&known.reach, whether.about.space()) {
        (Reach::Only(scopes), Some(space)) if scopes.allows(&ScopedOp::App { space, need }) => yes,
        (Reach::Only(_) | Reach::AllOfThePerson, _) => May::Never,
    }
}

impl Front {
    /// The account, as this server has read it.
    fn account_now(&self, account: &AccountId) -> Read<Account> {
        let now = self.now();
        match self.seat.own_copy(|db| in_the_state(db, account, now)) {
            Ok(Some(account)) => Read::Known(account),
            Ok(None) => Read::NotThere,
            Err(_) => Read::NotKnown(Why::Unreadable),
        }
    }

    fn signed() -> Read<Arc<Signed>> {
        Read::Known(Arc::new(Signed {
            mark: map(),
            bytes: Bytes::from_static(MAP.as_bytes()),
        }))
    }
}

impl Store for Front {
    type Seat = Seated;
    type Turn = Turn;

    async fn account(&self, account: &AccountId) -> Read<Account> {
        self.account_now(account)
    }

    async fn group_of(&self, account: &AccountId) -> Read<MetaGroupId> {
        match self.account_now(account) {
            Read::Known(_) => Read::Known(MetaGroupId::FIRST),
            Read::NotThere => Read::NotThere,
            Read::NotKnown(why) => Read::NotKnown(why),
        }
    }

    fn standing(&self) -> Standing {
        Standing::Works
    }

    async fn may(&self, whether: &Whether) -> Read<May> {
        Read::Known(may(whether))
    }

    async fn enters(&self, whether: &Whether) -> Read<(May, Option<Account>)> {
        let may = may(whether);
        let owner = match &may {
            May::Yes(yes) => yes.owner,
            May::Never
            | May::Smaller
            | May::Ended
            | May::Behind
            | May::Expired
            | May::Revoked(_) => None,
        };
        match owner.map(|owner| self.account_now(&owner)) {
            Some(Read::Known(account)) => Read::Known((may, Some(account))),
            Some(Read::NotThere) | None => Read::Known((may, None)),
            Some(Read::NotKnown(why)) => Read::NotKnown(why),
        }
    }

    async fn identity_keys(&self) -> Read<AnchorSet> {
        Read::Known(self.key.anchors.clone())
    }

    async fn key_standing(&self, signed: SignedWith, key: SignerId) -> Read<KeyStanding> {
        let is_the_one = (signed, key) == (self.key.signed, self.key.key);
        Read::Known(if is_the_one {
            KeyStanding::Good
        } else {
            KeyStanding::AnotherKey
        })
    }

    async fn look_with<T: Send + 'static>(
        &self,
        _whether: &Whether,
        _rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Read<Seen<T>> {
        // the lists of the people are not part of this simulation
        Read::NotKnown(Why::NoAnswer)
    }

    async fn catch_up(&self) -> Result<(), NodeError> {
        self.seat.read(|_| ()).await
    }

    async fn refresh(&self, _asked: AskedRefresh) -> Result<Refreshed, NodeError> {
        // the credentials here live longer than a course
        Ok(Refreshed::NotNow)
    }

    async fn assert_member(&self, _asked: AskedPaper) -> Result<Paper, NodeError> {
        // the servers here have no key of the group
        Ok(Paper::NotNow)
    }

    async fn visit(&self, _asked: AskedVisit) -> Result<Visited, NodeError> {
        Ok(Visited::NotNow)
    }

    async fn tell_who_is_out(&self, _account: &AccountId) -> Result<(), NodeError> {
        // the servers here have no off-site copy
        Ok(())
    }

    async fn proof(&self, _whether: &Whether) -> Read<Ended> {
        Read::NotKnown(Why::NoAnswer)
    }

    async fn stand(&self, _account: &AccountId) -> Read<ListPlace> {
        // the accounts here have no team log, and a device may know that
        Read::NotThere
    }

    async fn time(&self, _question: TimeQuestion) -> Read<TimeAnswer> {
        Read::NotKnown(Why::NoAnswer)
    }

    async fn space_head(&self, _head: SpaceHead) -> Read<SignedPaper<SpaceHead>> {
        Read::NotKnown(Why::NoAnswer)
    }

    async fn team_head(&self, _head: TeamHead) -> Read<SignedPaper<TeamHead>> {
        Read::NotKnown(Why::NoAnswer)
    }

    async fn log_ends(&self, _table: SignedEnds) -> Read<SignedPaper<SignedEnds>> {
        Read::NotKnown(Why::NoAnswer)
    }

    fn map_keys(&self) -> MapTrust {
        // no operator signs anything here
        MapTrust::default()
    }

    fn desks(&self) -> Option<&Desks> {
        None
    }

    fn prices(&self) -> Read<Arc<Prices>> {
        Read::NotKnown(Why::NoAnswer)
    }

    fn feed(&self) -> &Arc<Feed> {
        &self.feed
    }

    fn fair(&self) -> &Fair {
        self.machine.fair()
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

    fn enter(&self, who: &Share, moves: Moves) -> Result<Self::Seat, TooFast> {
        self.machine.enter(who, moves)
    }

    fn charge(&self, who: &Share, bytes: ByteSize) {
        self.machine.charge(who, bytes);
    }

    async fn turn(&self, who: &Share, way: Direction, _size: ByteSize) -> Option<Turn> {
        self.machine.turn(who, way).await
    }

    async fn row_for(&self, whether: &Whether, place: &Place) -> Result<RowSays, NodeError> {
        let row = self.row(place).await?;
        Ok(match (may(whether), row) {
            (May::Yes(_), Some(row)) => RowSays::There(Box::new(row)),
            (May::Yes(_), None) => RowSays::NotThere,
            (
                May::Never
                | May::Smaller
                | May::Ended
                | May::Behind
                | May::Expired
                | May::Revoked(_),
                _,
            ) => RowSays::RightGone,
        })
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
        which: WhichObjects,
        after: Option<String>,
    ) -> Result<Vec<ListedRow>, NodeError> {
        let shelf = shelf.clone();
        let page = self
            .seat
            .read(move |db| page(db, &shelf, which, after.as_deref()));
        page.await?
            .map_err(|why| NodeError::Internal(why.to_string()))
    }

    /// Opens a session, as the node does it, and puts the bytes on the disks.
    async fn write<B>(
        &self,
        bucket: &Bucket,
        quota: QuotaCheck,
        length: u64,
        body: B,
    ) -> Result<OnDisks, NodeError>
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
        let written = BodyWritten {
            chunks: vec![chunk],
            md5: String::new(),
            sha256: String::new(),
            size,
            session: Some(session),
            receipts: Vec::new(),
            quota,
        };
        Ok(OnDisks::of(written).expect("it has a session"))
    }

    async fn propose(&self, _by: By, request: RaftRequest) -> Result<Said, NodeError> {
        self.seat.propose(request).await.map(Said::Done)
    }

    /// Every server reaches the bytes of all of them (see [`Disks`]), so this one says that they are there. No device here checks the
    /// signature.
    async fn stored(&self, object: &Wanted) -> Result<Stored, NodeError> {
        let lies = where_lies(object.place.bucket().as_str(), object.place.key())
            .ok_or_else(|| NodeError::Internal("an object without a name".to_string()))?;
        let me = u8::try_from(self.seat.me).expect("a few servers");
        let text = ReceiptText {
            node: NodeId::from_bytes([me; 48]),
            space: lies.space,
            name: lies.name,
            hash: object.mark.hash,
            parts: List::new(vec![ShardPlace::new(0).expect("the first place")])
                .expect("one place"),
            map: map(),
            time: self.now(),
        };
        let receipt = PackReceipt {
            text,
            signatures: Signatures::new(vec![me]).expect("its length"),
            public: PublicKey::new(vec![me]).expect("its length"),
        };
        Ok(Stored {
            pieces: Pieces::Home {
                may_lose: MayLose::OneServer,
            },
            receipts: vec![receipt],
        })
    }

    async fn health(&self, _object: &Wanted) -> Result<ObjectHealth, NodeError> {
        Ok(ObjectHealth::Whole {
            read: Setting::Unset,
            pieces: Pieces::Home {
                may_lose: MayLose::OneServer,
            },
        })
    }

    async fn forget(&self, written: &OnDisks) {
        let session = written.session();
        // what cannot be ended now ends by itself after some days, as in the node
        let _ = self
            .seat
            .propose(RaftRequest::SessionAbort { session, at: 0 })
            .await;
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

/// What each server knows about the one key that signs credentials here. It is good from the beginning to the end.
struct GroupKey {
    anchors: AnchorSet,
    signed: SignedWith,
    key: SignerId,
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
                from: AnchorsFrom::Map(map()),
                ..AnchorSet::empty()
            },
        }
    }

    /// What the servers know of it.
    fn known(&self) -> GroupKey {
        GroupKey {
            anchors: self.anchors.clone(),
            signed: SignedWith {
                group: self.certificate.group,
                epoch: self.certificate.epoch,
            },
            key: self.signer.public().id(),
        }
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

    /// A device of the simulation waits for its answer.
    async fn left(&mut self) {
        std::future::pending().await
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

/// The bytes of a pack that this simulation sends, without its header: one piece, and a trailer of the length that goes with one.
const PIECE: u32 = 600;
const TRAILER: usize = 103;

/// A small pack, as far as somebody without its key can tell: a header that is right, and behind it bytes that look random. They come
/// from the text, so one text is one pack.
pub(super) fn pack(text: &str) -> Vec<u8> {
    let header = PackHeader {
        class: PackClass::Repository,
        key_epoch: Epoch::new(1).expect("an epoch"),
        chunk_count: 1,
        body_len: PackLen::new(PIECE),
        pad_len: PackLen::ZERO,
    };
    let mut sealed = vec![0; TRAILER + usize::try_from(PIECE).expect("a small number")];
    blake3::Hasher::new()
        .update(text.as_bytes())
        .finalize_xof()
        .fill(&mut sealed);
    [&header.to_bytes()[..], &sealed].concat()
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
        let accounts: BTreeMap<AccountId, AccountRow> = people
            .iter()
            .map(|person| (person.account, row(&person.account)))
            .collect();
        let group = Group::new(servers, seed, counts, accounts.into_values().collect());
        tokio::spawn(Arc::clone(&group).live());
        let mut drawn = Drawn(Rng(seed
            .wrapping_add(0x5eed)
            .wrapping_mul(0x2545_f491_4f6c_dd1d)
            | 1));
        let authority = Authority::new(&mut drawn);
        let key = Arc::new(authority.known());
        let disks = Arc::new(Disks::default());
        let front = |me| Front {
            seat: Seat {
                group: Arc::clone(&group),
                me,
            },
            disks: Arc::clone(&disks),
            machine: Machine::start(setup),
            feed: Feed::new(Arc::new(NoNews), Room::STANDARD),
            key: Arc::clone(&key),
        };
        let servers = (1..=servers).map(|me| Verbs::new(front(me), Judge::new(), Rules::STANDARD));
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
            let from = ComesFrom::from_bytes([0; 16]);
            let guest = site.servers[0].enter(Link { exporter, from });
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

    /// Notes that a device did not hear what became of its question.
    pub(super) fn unsure(&self) {
        self.questions.lock().expect("a number").1 += 1;
    }

    pub(super) fn any_server(&self) -> u64 {
        1 + self.group.below(self.group.size())
    }

    /// Sends a pack that has no name yet.
    pub(super) async fn put(
        &self,
        device: usize,
        server: u64,
        class: ObjectClass,
        bytes: &[u8],
    ) -> Result<Heard<PackPutAnswer>, String> {
        let hash = pack_name(bytes);
        let ask = PackPut {
            space: self.people[device].space,
            pack: pack_id(&hash),
            length: ObjectLength::new(bytes.len() as u64).expect("a small pack"),
            hash,
            map: map(),
            class,
        };
        self.ask(device, server, ask, bytes.to_vec()).await
    }

    /// Gives an upload its name. The server that took it has to be asked: the others do not know it.
    pub(super) async fn commit(
        &self,
        device: usize,
        server: u64,
        upload: UploadId,
        name: &ObjectName,
    ) -> Result<Heard<PackCommitAnswer>, String> {
        let ask = PackCommit {
            space: self.people[device].space,
            upload,
            name: name.clone(),
        };
        self.ask(device, server, ask, Vec::new()).await
    }

    /// Takes an upload back. Only the server that has it can do that.
    pub(super) async fn cancel(
        &self,
        device: usize,
        server: u64,
        upload: UploadId,
    ) -> Result<Heard<PackCancelAnswer>, String> {
        let ask = PackCancel { upload };
        self.ask(device, server, ask, Vec::new()).await
    }

    /// A part of the network with the leader in it that is too small to choose one of its own.
    pub(super) fn small_part_with(&self, leader: u64) -> Vec<u64> {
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

    pub(super) async fn until_another_leads(&self, than: u64) {
        for _ in 0..2_000 {
            if self.group.leads_now().is_some_and(|leader| leader != than) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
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

/// One course on a clock and a thread of its own.
pub(super) fn runs<T>(course: impl std::future::Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    runtime.block_on(course)
}
