//! A storage for the tests: nodes in this process that speak azlin/1 over real QUIC and keep
//! everything in memory.
//!
//! It is no copy of the server. It does what the protocol says in the shortest way, counts what
//! counted, and does what no honest server does when a test asks for it: it loses an answer, comes
//! late, or lies.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use azlin_chain::{
    ChainId, LogEnd, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows, RestoreSig,
    RestoreSigner, RowName, SpaceLog,
};
use azlin_client::{Anchors, NodeAt, NodeId};
use azlin_cluster_map::{
    fixture,
    keys::MapKey,
    map::{ClusterMap, Rule},
    names::{LinkId, MapHash as MapName},
    open::{SignedMap, SignedSeeds},
    pay_at::PayAt,
    sign::MapRow,
};
use azlin_content::{PackId, PackName};
use azlin_contract::native::{RequestPrefix, Verb, REQUEST_PREFIX_BYTES};
use azlin_mesh::{
    proof::{self, Part},
    NetworkKind, SUITE,
};
use azlin_regbase::{
    ClientVersion, DocumentKey, Exporter, Features, LogIndex, MetaGroupEpoch, MetaGroupId,
};
use azlin_seams::{AccountId, Epoch, Hash48, RestoreEpoch, SpaceId, Span, Stamp};
use azlin_sync_node::{HeadValue, Order, SignedRecord, What};
use azlin_wire::{
    body::Body,
    frame::{frame, room, FRAME_PREFIX_BYTES},
    head::Header,
    ids::{Again, HeadNumber, MapEpoch, MapHash, MapMark, Named, ObjectName, UploadId},
    question::{Answer, Answered, Question},
    refuse::{
        self, Conflict, Forbidden, Lagging, Leader, MapStale, Missing, NotFound, ObjectNames,
        QuotaExceeded, QuotaLine, Refusal, RetryAfter, WhyForbidden, WhyWait,
    },
    values::{
        Amount, List, ObjectLength, PublicKey, ReadBytes, ReadLength, Seconds, Setting, ShardPlace,
        Signatures, Told, Wait,
    },
    verbs::*,
};
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use noq::{crypto::rustls::QuicServerConfig, Connection, Incoming, RecvStream, SendStream, VarInt};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    server::AlwaysResolvesServerRawPublicKeys,
    sign::CertifiedKey,
};

use super::{
    group::{later, Group, NOW},
    person::{Person, Random, ACCOUNT},
};

/// What happens to the next question with a verb, instead of an ordinary answer.
#[derive(Clone, Debug)]
pub enum Fate {
    /// Nothing special. For a test that means the question after the next one.
    AsAlways,
    /// It never arrives.
    QuestionLost,
    /// The node does what was asked, and nobody hears of it.
    AnswerLost,
    /// The node does what was asked, and keeps its answer for so long.
    Held(Duration),
    /// The node reads it and says nothing, for as long as the connection lasts.
    Silence,
    /// Only for `head_set`: it is stuck on the way, and arrives right before the next one does.
    Late,
    Refused(Refusal),
    /// The same, with something behind it.
    RefusedWith(Refusal, Vec<u8>),
    /// The node says these bytes and does nothing.
    Says(Vec<u8>),
}

impl Fate {
    /// The node gives this answer and does nothing.
    pub fn says(answer: impl Answer) -> Fate {
        Fate::says_with(answer, &[])
    }

    /// The same, with these bytes behind the answer.
    pub fn says_with(answer: impl Answer, body: &[u8]) -> Fate {
        Fate::Says(done(answer, body))
    }

    /// The node shows this in place of the object that was asked for.
    pub fn shows(object: &[u8]) -> Fate {
        let length = object.len() as u64;
        let answer = ObjectGetAnswer {
            whole: ReadLength::new(length).unwrap(),
            hash: azlin_content::pack::pack_name(object),
            length: ReadBytes::new(length).unwrap(),
        };
        Fate::says_with(answer, object)
    }
}

#[derive(Clone, Debug)]
pub struct Object {
    pub bytes: Vec<u8>,
    pub hash: PackName,
}

#[derive(Clone, Debug)]
pub struct Head {
    pub number: HeadNumber,
    pub value: HeadValue,
    pub restores: RestoreEpoch,
}

/// A signed restore, and everything that survived it.
pub struct Announced {
    record: RestoreRecord,
    rows: RestoreRows,
}

impl Announced {
    /// The document for somebody who may see these rows.
    pub fn shown(&self, may_see: impl Fn(&RowName) -> bool) -> Vec<u8> {
        let (record, rows) = (self.record.clone(), self.rows.show(may_see).unwrap());
        let document = SignedRestore::try_from(RestoreNotice { record, rows }).unwrap();
        document.encode().unwrap()
    }
}

struct Upload {
    space: SpaceId,
    pack: PackId,
    class: ObjectClass,
    hash: PackName,
    bytes: Vec<u8>,
    /// It was committed.
    is_done: bool,
}

/// What the nodes of a storage share.
pub struct State {
    pub group: Arc<Group>,
    /// The signed map, and which one it is.
    pub map: Option<(MapMark, Vec<u8>)>,
    /// The signed list of the first servers, which a stranger gets in place of the map. It names no server: a client keeps those that it has.
    pub list: Vec<u8>,
    pub objects: BTreeMap<(SpaceId, ObjectName), Object>,
    /// What was deleted and can still come back.
    pub hidden: BTreeMap<(SpaceId, ObjectName), Object>,
    /// The orders that were carried out.
    pub orders: Vec<SignedRecord>,
    pub heads: BTreeMap<SpaceId, Head>,
    /// The restore that set a space back to a copy. A space that is not here was never set back.
    pub restores: BTreeMap<SpaceId, RestoreEpoch>,
    /// The notices of restores, as documents.
    pub notices: BTreeMap<(SpaceId, RestoreEpoch), Vec<u8>>,
    /// The restores of the whole storage ([`Storage::announce_rows`]).
    pub announced: BTreeMap<RestoreEpoch, Announced>,
    /// The account has no room for files any more. Entries and lists are still taken.
    pub full: bool,
    /// The key of the space that counts.
    pub key: Epoch,
    uploads: BTreeMap<u128, Upload>,
    next_upload: u128,
    /// The commits that made an object.
    pub commits: Vec<ObjectName>,
    /// How often a head was moved.
    pub moves: usize,
    /// The questions as they came: which node, which verb.
    pub asked: Vec<(usize, Verb)>,
    /// The questions for a list of spaces, as they came.
    pub lists: Vec<SpaceList>,
    /// The connections on which somebody has shown a credential, by what only the two ends of each know.
    known: BTreeSet<[u8; proof::EXPORTER_BYTES]>,
    /// The bytes of all questions, `hello` included.
    pub heard: usize,
    /// What a client did before a [`Proving::Late`] node had proved itself.
    pub early: Vec<&'static str>,
    /// How many connections were made, and to which node.
    pub made: Vec<usize>,
    /// The connections that are open now, by the node.
    pub open: Vec<usize>,
    fates: Vec<(Verb, Fate)>,
    /// What is stuck on the way ([`Fate::Late`]).
    stuck: Vec<(HeadSet, Vec<u8>)>,
    /// These nodes have not come as far as the others, and say so.
    pub late: BTreeSet<usize>,
    /// These nodes lie: they show this head, and say that they lead.
    pub lies: BTreeMap<usize, Head>,
    /// These nodes have lost the others of their group, and say so to every `hello`.
    pub cut_off: BTreeSet<usize>,
    /// Every node has these objects, and no list of a node names them.
    pub unlisted: BTreeSet<ObjectName>,
    /// These nodes are in no map that is made from now on.
    pub taken_out: BTreeSet<usize>,
    /// Where a person pays, in every map that is made from now on.
    pub pay_at: PayAt,
    /// The node that leads.
    pub leader: usize,
    /// What these nodes hold for the time of the storage. All others say [`NOW`].
    pub clocks: BTreeMap<usize, Stamp>,
    /// The metadata group has only a few of its members now, and signs nothing.
    pub signs_nothing: bool,
    /// What the nodes tell on the next lines that stay open, one script for each line.
    pub scripts: VecDeque<Vec<Tell>>,
    /// The lines that were opened.
    pub lines: Vec<Line>,
}

/// A line that stays open, as the node has seen it.
#[derive(Clone, Debug)]
pub struct Line {
    pub node: usize,
    pub asked: Watch,
    /// The spaces that the device has named.
    pub named: BTreeMap<SpaceId, Level>,
    /// How many parts of its list the device has compared.
    pub compared: usize,
}

impl State {
    pub fn count(&self, verb: Verb) -> usize {
        self.asked
            .iter()
            .filter(|(_, asked)| *asked == verb)
            .count()
    }

    /// What becomes of the next question with this verb. Several for one verb come in their order.
    pub fn fate(&mut self, verb: Verb, fate: Fate) {
        self.fates.push((verb, fate));
    }

    /// From now on every question has an ordinary answer.
    pub fn no_more_fates(&mut self) {
        self.fates.clear();
    }

    fn next_fate(&mut self, verb: Verb) -> Option<Fate> {
        let at = self.fates.iter().position(|(of, _)| *of == verb)?;
        Some(self.fates.remove(at).1)
    }

    /// The nodes throw away every upload that was not committed, as after a day.
    pub fn forget_uploads(&mut self) {
        self.uploads.retain(|_, upload| upload.is_done);
    }

    pub fn open_uploads(&self) -> usize {
        self.uploads
            .values()
            .filter(|upload| !upload.is_done)
            .count()
    }

    fn last_restore_of(&self, space: SpaceId) -> RestoreEpoch {
        let never = RestoreEpoch::new(0);
        self.restores.get(&space).copied().unwrap_or(never)
    }

    /// Puts a head there as no honest server would: without a `head_set`.
    pub fn show(&mut self, space: SpaceId, number: u64, value: HeadValue, restores: u64) {
        let head = Head {
            number: HeadNumber::new(number).expect("a number of a head"),
            value,
            restores: RestoreEpoch::new(restores),
        };
        self.heads.insert(space, head);
    }

    /// The time, as this node says it.
    fn time_of(&self, node: usize) -> Stamp {
        self.clocks.get(&node).copied().unwrap_or(NOW)
    }
}

/// How a node proves itself.
pub enum Proving {
    /// With its own keys, for this connection.
    Honestly,
    /// With bytes that somebody recorded on another connection.
    With(Vec<u8>),
    /// With its own keys, for this connection, as a server of a network of this kind.
    As(NetworkKind),
    /// Honestly, after so long. Until then it listens and notes in [`State::early`] what comes.
    Late(Duration),
    /// Not at all: it takes the connection and says nothing on it.
    Never,
}

pub struct Storage {
    state: Arc<Mutex<State>>,
    ids: Arc<Mutex<Vec<NodeId>>>,
    nodes: Vec<Running>,
    person: Person,
}

struct Running {
    at: NodeAt,
    endpoint: noq::Endpoint,
}

struct Node {
    index: usize,
    /// The ids of all nodes, for the name of the one that leads.
    ids: Arc<Mutex<Vec<NodeId>>>,
    key: DocumentKey,
    /// The same key, for the proof on a connection.
    keys: SigningKeys,
    proving: Proving,
    person: Person,
    state: Arc<Mutex<State>>,
}

impl Storage {
    /// Starts so many nodes. They have a signed map with all of them.
    pub fn start(nodes: usize) -> Storage {
        Storage::start_for(nodes, ACCOUNT)
    }

    /// A storage whose person is of this account.
    pub fn start_for(nodes: usize, account: AccountId) -> Storage {
        let mut storage = Storage::without_map();
        let group = Arc::clone(&storage.state().group);
        storage.person = Person::new(&group, account);
        for _ in 0..nodes {
            storage.add_node(Proving::Honestly);
        }
        storage.publish_map(1);
        storage
    }

    pub fn without_map() -> Storage {
        let group = Arc::new(Group::default());
        Storage {
            person: Person::new(&group, ACCOUNT),
            state: Arc::new(Mutex::new(State {
                group,
                map: None,
                list: Vec::new(),
                objects: BTreeMap::new(),
                hidden: BTreeMap::new(),
                orders: Vec::new(),
                heads: BTreeMap::new(),
                restores: BTreeMap::new(),
                notices: BTreeMap::new(),
                announced: BTreeMap::new(),
                full: false,
                key: Epoch::new(1).unwrap(),
                uploads: BTreeMap::new(),
                next_upload: 1,
                commits: Vec::new(),
                moves: 0,
                asked: Vec::new(),
                lists: Vec::new(),
                known: BTreeSet::new(),
                heard: 0,
                early: Vec::new(),
                made: Vec::new(),
                open: Vec::new(),
                fates: Vec::new(),
                stuck: Vec::new(),
                late: BTreeSet::new(),
                lies: BTreeMap::new(),
                cut_off: BTreeSet::new(),
                unlisted: BTreeSet::new(),
                taken_out: BTreeSet::new(),
                pay_at: PayAt::Nobody,
                leader: 0,
                clocks: BTreeMap::new(),
                signs_nothing: false,
                scripts: VecDeque::new(),
                lines: Vec::new(),
            })),
            ids: Arc::new(Mutex::new(Vec::new())),
            nodes: Vec::new(),
        }
    }

    /// One node more, with keys of its own. Says its id and its address.
    pub fn add_node(&mut self, proving: Proving) -> NodeAt {
        let key = DocumentKey::generate(&mut Random).unwrap();
        // Two bytes name the suite, and the seeds follow.
        let keys = SigningKeys::from_bytes(SUITE, &key.secret()[2..]).unwrap();
        let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let endpoint = noq::Endpoint::server(server_config(), any).unwrap();
        let at = NodeAt {
            id: NodeId::of(&keys.verify_keys()),
            address: endpoint.local_addr().unwrap(),
        };
        let node = Arc::new(Node {
            index: self.nodes.len(),
            ids: Arc::clone(&self.ids),
            key,
            keys,
            proving,
            person: self.person.clone(),
            state: Arc::clone(&self.state),
        });
        let door = endpoint.clone();
        tokio::spawn(async move {
            while let Some(incoming) = door.accept().await {
                tokio::spawn(serve(Arc::clone(&node), incoming));
            }
        });
        self.ids.lock().unwrap().push(at.id);
        self.nodes.push(Running { at, endpoint });
        at
    }

    /// Signs a map with all the nodes. From now on they go by it.
    pub fn publish_map(&self, epoch: u64) {
        self.publish_map_by(&fixture::map_key(0), epoch);
    }

    /// The same with another map key. The root has vouched for it.
    pub fn publish_map_by(&self, key: &MapKey, epoch: u64) {
        let epoch = MapEpoch::new(epoch).unwrap();
        let (map, row) = self.map_row(key, epoch);
        let list = SignedSeeds::of(&row, &map, &fixture::vouched(key, 0));
        let signed = self.signed_map(key, epoch);
        let mut state = self.state();
        state.map = Some(signed);
        state.list = list.to_bytes().expect("bytes");
    }

    /// The operator says with these keys that the storage was set back to a copy, and that the log of
    /// this space ends there with `end`.
    pub fn announce(&self, keys: &[MapKey], number: u64, space: SpaceId, end: LogEnd) {
        let number = RestoreEpoch::new(number);
        let before = RestoreEpoch::ZERO;
        let rows = RestoreRows::new([RestoreRow::Log { space, end, before }]).unwrap();
        let bytes = Storage::signed_restore(keys, number, rows).shown(|_| true);
        self.state().notices.insert((space, number), bytes);
    }

    /// The operator says with these keys that the whole storage was set back to a copy, and that this has survived. Each space shows its own rows
    /// and the one of the team log, and so does the question without a space, which shows no row to a stranger.
    pub fn announce_rows(&self, keys: &[MapKey], number: u64, rows: Vec<RestoreRow>) {
        let number = RestoreEpoch::new(number);
        let rows = RestoreRows::new(rows).unwrap();
        let announced = Storage::signed_restore(keys, number, rows);
        self.state().announced.insert(number, announced);
    }

    /// A restore with the signatures of these keys. The rows say of what.
    pub fn signed_restore(keys: &[MapKey], number: RestoreEpoch, rows: RestoreRows) -> Announced {
        let mut record = rows.record(number, NOW).unwrap();
        let signed = record.signed_bytes();
        let signature = |key: &MapKey| RestoreSig {
            by: RestoreSigner::MapKey,
            key: Hash48::from_bytes(*key.public().map_key_id().bytes()),
            sig: key.sign_restore(&signed).unwrap(),
        };
        record.signatures = keys.iter().map(signature).collect();
        Announced { record, rows }
    }

    /// A map with all the nodes, and which one it is.
    pub fn signed_map(&self, key: &MapKey, epoch: MapEpoch) -> (MapMark, Vec<u8>) {
        let (_, row) = self.map_row(key, epoch);
        let signed = SignedMap::of(&row, &fixture::vouched(key, 0));
        let bytes = signed.to_bytes().expect("bytes");
        (row.mark().expect("a number"), bytes)
    }

    fn map_row(&self, key: &MapKey, epoch: MapEpoch) -> (ClusterMap, MapRow) {
        let mut map = fixture::first(CLUSTER, Rule::ONE_SERVER, 0);
        map.epoch = epoch.get();
        map.dcs.push(fixture::dc(1));
        let taken_out = {
            let state = self.state();
            state.group.stands_in(&mut map);
            map.pay_at = state.pay_at.clone();
            state.taken_out.clone()
        };
        for (number, node) in (1..).zip(&self.nodes) {
            if taken_out.contains(&(number as usize - 1)) {
                continue;
            }
            let mut server = fixture::server(number, 1);
            server.link = LinkId::parse(&node.at.id.to_string()).unwrap();
            server.udp = vec![node.at.address];
            map.servers.push(server);
            map.disks.push(fixture::disk(number, number));
        }
        // Each map names the one before it. Whoever reads one map alone cannot see whether that is so.
        if epoch != MapEpoch::FIRST {
            map.prev = MapName::from_bytes([7; 48]);
        }
        let row = key.sign(&map).expect("signs");
        (map, row)
    }

    pub fn anchors() -> Anchors {
        Anchors {
            root: fixture::root().id(),
            cluster: Some(CLUSTER.to_string()),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn nodes(&self) -> Vec<NodeAt> {
        self.nodes.iter().map(|node| node.at).collect()
    }

    pub fn person(&self) -> &Person {
        &self.person
    }

    /// The node goes, as after a power cut: it says no goodbye that a client could rely on.
    pub fn kill(&self, node: usize) {
        self.nodes[node].endpoint.close(VarInt::from_u32(0), b"");
    }
}

const CLUSTER: &str = "eu1";

/// TLS with a raw key that is made for this one node.
fn server_config() -> noq::ServerConfig {
    let provider = Arc::new(azlin_tls::quic::quic_provider());
    // What stands before the 32 bytes of an Ed25519 key in its private form (PKCS 8).
    let mut private = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    private.extend_from_slice(&[7; 32]);
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(private));
    let key = provider.key_provider.load_private_key(key).unwrap();
    let public = key.public_key().unwrap().as_ref().to_vec();
    let key = CertifiedKey::new(vec![CertificateDer::from(public)], key);
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
            key,
        ))));
    tls.alpn_protocols = vec![azlin_wire::open::ALPN.to_vec()];
    noq::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()))
}

/// A connection, from the proof of the node to its end.
async fn serve(node: Arc<Node>, incoming: Incoming) -> Option<()> {
    let connection = incoming.await.ok()?;
    tokio::spawn(watch(Arc::clone(&node), connection.clone()));
    let mut exporter = [0; proof::EXPORTER_BYTES];
    connection
        .export_keying_material(&mut exporter, proof::CLIENT_EXPORTER, &[])
        .ok()?;
    let own = match &node.proving {
        Proving::Honestly => proof::make_for_client(&node.keys, &exporter, &mut OsRng).ok()?,
        Proving::With(bytes) => bytes.clone(),
        Proving::As(kind) => {
            let (keys, name) = (&node.keys, proof::CLIENT_NETWORK);
            let own = NodeId::of(&keys.verify_keys());
            let part = Part::ForClient;
            proof::make(keys, part, *kind, name, &own, &exporter, &mut OsRng).ok()?
        }
        Proving::Late(wait) => {
            let came = tokio::time::timeout(*wait, first_sign_of(&connection)).await;
            let was_asked = node.person.was_asked() > 0;
            let mut state = node.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.early.extend(came.ok().flatten());
            state.early.extend(was_asked.then_some("a signature"));
            proof::make_for_client(&node.keys, &exporter, &mut OsRng).ok()?
        }
        Proving::Never => {
            connection.closed().await;
            return None;
        }
    };
    let mut stream = connection.open_uni().await.ok()?;
    stream.write_all(&own).await.ok()?;
    stream.finish().ok()?;
    loop {
        let (send, receive) = connection.accept_bi().await.ok()?;
        let node = Arc::clone(&node);
        tokio::spawn(answer(node, connection.clone(), exporter, send, receive));
    }
}

/// Counts a connection as long as it is open.
async fn watch(node: Arc<Node>, connection: Connection) {
    let index = node.index;
    let state = || node.state.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut state = state();
        state.made.push(index);
        state.open.push(index);
    }
    connection.closed().await;
    let mut state = state();
    let place = state.open.iter().position(|open| *open == index);
    state.open.remove(place.expect("it was counted"));
}

/// Waits for whatever a client can send on a connection. None when the connection ends.
async fn first_sign_of(connection: &Connection) -> Option<&'static str> {
    tokio::select! {
        stream = connection.accept_bi() => stream.ok().map(|_| "a question"),
        stream = connection.accept_uni() => stream.ok().map(|_| "a stream"),
        datagram = connection.read_datagram() => datagram.ok().map(|_| "a datagram"),
    }
}

/// What goes back on the stream of a question.
enum Said {
    This(Vec<u8>),
    Cut,
    Nothing,
}

async fn answer(
    node: Arc<Node>,
    connection: Connection,
    exporter: [u8; proof::EXPORTER_BYTES],
    mut send: SendStream,
    mut receive: RecvStream,
) -> Option<()> {
    let mut prefix = [0; REQUEST_PREFIX_BYTES];
    receive.read_exact(&mut prefix).await.ok()?;
    let prefix = RequestPrefix::parse(&prefix).expect("a prefix");
    let mut header = vec![0; prefix.header_len as usize];
    receive.read_exact(&mut header).await.ok()?;
    let question = Question::decode(prefix.verb, &header).expect("a question");
    if let Question::Watch(watch) = question {
        return tells(node, connection, exporter, watch, send, receive).await;
    }
    let body = receive.read_to_end(64 << 20).await.ok()?;
    let body = &body[..];
    question
        .body()
        .fits(body.len() as u64)
        .expect("the body of this question");
    let mut held = Duration::ZERO;
    let answer = {
        let mut state = node.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.asked.push((node.index, prefix.verb));
        state.heard += REQUEST_PREFIX_BYTES + header.len() + body.len();
        if let Question::SpaceList(list) = &question {
            state.lists.push(list.clone());
        }
        if prefix.verb == Verb::HeadSet {
            for (set, body) in std::mem::take(&mut state.stuck) {
                head_set(&mut state, &set, &body);
            }
        }
        let fate = if prefix.verb == Verb::Hello && state.cut_off.contains(&node.index) {
            let wait = Wait::new(5).unwrap();
            let why = WhyWait::TooFew;
            Some(Fate::Refused(RetryAfter { wait, why }.into()))
        } else {
            state.next_fate(prefix.verb)
        };
        match fate {
            Some(Fate::QuestionLost) => Said::Cut,
            Some(Fate::Silence) => Said::Nothing,
            Some(Fate::Late) => {
                let Question::HeadSet(set) = question else {
                    panic!("only a `head_set` gets stuck here");
                };
                state.stuck.push((set, body.to_vec()));
                Said::Cut
            }
            Some(Fate::Says(bytes)) => Said::This(bytes),
            Some(Fate::Refused(why)) => Said::This(refused(why, &[])),
            Some(Fate::RefusedWith(why, body)) => Said::This(refused(why, &body)),
            Some(Fate::AnswerLost) => {
                node.reply(&mut state, question, body, &exporter);
                Said::Cut
            }
            Some(Fate::Held(by)) => {
                held = by;
                Said::This(node.reply(&mut state, question, body, &exporter))
            }
            Some(Fate::AsAlways) | None => {
                Said::This(node.reply(&mut state, question, body, &exporter))
            }
        }
    };
    tokio::time::sleep(held).await;
    match answer {
        Said::This(bytes) => {
            send.write_all(&bytes).await.ok()?;
            send.finish().ok()?;
            // The stream goes with this function, and the client has to have it before.
            let _ = send.stopped().await;
        }
        Said::Cut => {
            let _ = send.reset(VarInt::from_u32(0));
        }
        Said::Nothing => {
            connection.closed().await;
        }
    }
    Some(())
}

/// What a node does on a line that stays open.
#[derive(Clone, Debug)]
pub enum Tell {
    News(WatchNews),
    /// It ends the line in the ordinary way.
    End,
    /// It breaks off in the middle of a piece of news.
    Break,
}

/// Reads which spaces the device wants to hear of, tells what stands in the next script, and then listens.
async fn tells(
    node: Arc<Node>,
    connection: Connection,
    exporter: [u8; proof::EXPORTER_BYTES],
    watch: Watch,
    mut send: SendStream,
    mut receive: RecvStream,
) -> Option<()> {
    let state = || node.state.lock().unwrap_or_else(PoisonError::into_inner);
    let first = watch.first.get() as usize;
    let fate = {
        let mut state = state();
        state.asked.push((node.index, Verb::Watch));
        state.next_fate(Verb::Watch)
    };
    if let Some(Fate::Refused(why)) = fate {
        send.write_all(&refused(why, &[])).await.ok()?;
        send.finish().ok()?;
        let _ = send.stopped().await;
        return Some(());
    }
    let (script, line) = {
        let mut state = state();
        state.lines.push(Line {
            node: node.index,
            asked: watch,
            named: BTreeMap::new(),
            compared: 0,
        });
        (state.scripts.pop_front(), state.lines.len() - 1)
    };
    let alive = Seconds::new(5).unwrap();
    send.write_all(&done(WatchAnswer { alive }, &[]))
        .await
        .ok()?;
    while state().lines[line].named.len() < first {
        hears_a_wish(&node, line, &exporter, &mut send, &mut receive).await?;
    }
    for tell in script.unwrap_or_default() {
        match tell {
            Tell::News(news) => send.write_all(&frame(&news).unwrap()).await.ok()?,
            Tell::End => {
                send.finish().ok()?;
                let _ = send.stopped().await;
                return Some(());
            }
            Tell::Break => {
                send.write_all(&[0, 0]).await.ok()?;
                let _ = send.finish();
                let _ = send.stopped().await;
                return Some(());
            }
        }
    }
    while hears_a_wish(&node, line, &exporter, &mut send, &mut receive)
        .await
        .is_some()
    {}
    // Whoever has nothing more to say may still want to hear.
    connection.closed().await;
    None
}

/// Reads one wish, and compares its heads when the device asks for that. None when there is no further one.
async fn hears_a_wish(
    node: &Node,
    line: usize,
    exporter: &[u8; proof::EXPORTER_BYTES],
    send: &mut SendStream,
    receive: &mut RecvStream,
) -> Option<()> {
    let mut prefix = [0; FRAME_PREFIX_BYTES];
    receive.read_exact(&mut prefix).await.ok()?;
    let mut wish = vec![0; room::<WatchWish>(prefix).expect("a length")];
    receive.read_exact(&mut wish).await.ok()?;
    let differ = {
        let mut state = node.state.lock().unwrap_or_else(PoisonError::into_inner);
        match WatchWish::read(&wish).expect("a wish").wish {
            Wish::Spaces { wanted } => {
                let named = wanted.into_vec().into_iter();
                let named = named.map(|wanted| (wanted.space, wanted.level));
                state.lines[line].named.extend(named);
                return Some(());
            }
            Wish::Compare { ranges } => {
                state.lines[line].compared += ranges.as_slice().len();
                let same = |range: &SpaceRange| {
                    let heads = state.heads.range(range.from..=range.to);
                    let heads = heads.map(|(space, head)| (*space, Some(head.number)));
                    SpaceRange::fingerprint_of(exporter, heads) == range.fingerprint
                };
                let ranges = ranges.into_vec().into_iter();
                let spans = ranges.filter(|range| !same(range)).map(|range| SpaceSpan {
                    from: range.from,
                    to: range.to,
                });
                List::new(spans.collect()).unwrap()
            }
        }
    };
    let news = news(0, News::Differ { spans: differ });
    send.write_all(&frame(&news).unwrap()).await.ok()
}

/// A piece of news at this place in the log of the metadata group.
pub fn news(index: u64, news: News) -> WatchNews {
    WatchNews {
        at: Position {
            group: MetaGroupId::new(0),
            epoch: MetaGroupEpoch::new(1),
            index: LogIndex::new(index),
        },
        news,
    }
}

fn done<A: Answer>(said: A, body: &[u8]) -> Vec<u8> {
    written(&Answered::Done(said), body)
}

fn refused(why: impl Into<Refusal>, body: &[u8]) -> Vec<u8> {
    written(&Answered::<PingAnswer>::Refused(why.into()), body)
}

fn written<A: Answer>(answer: &Answered<A>, body: &[u8]) -> Vec<u8> {
    let mut bytes = answer.start().expect("an answer");
    bytes.extend_from_slice(body);
    bytes
}

/// The name of a map with this number that nobody has.
pub fn some_map(number: u64) -> MapMark {
    let hash = MapHash::from_bytes([5; 48]);
    MapMark::new(MapEpoch::new(number).unwrap(), hash).unwrap()
}

impl Node {
    fn reply(
        &self,
        state: &mut State,
        question: Question,
        body: &[u8],
        exporter: &[u8; proof::EXPORTER_BYTES],
    ) -> Vec<u8> {
        match question {
            Question::Hello(hello) => self.hello(state, &hello, body, exporter),
            Question::Ping(ping) => {
                let time = if state.signs_nothing {
                    Told::NotThere
                } else {
                    let time = state.time_of(self.index);
                    Told::Known(state.group.says_time(&ping.nonce, time))
                };
                let answer = PingAnswer {
                    load: Load::Free,
                    says: NodeSays::Alive,
                    time,
                };
                done(answer, &[])
            }
            Question::MapGet(asked) => {
                let Some((map, bytes)) = &state.map else {
                    return refused(
                        NotFound {
                            what: Missing::Object,
                        },
                        &[],
                    );
                };
                let has = HasMap::Map { map: *map };
                let (body, bytes) = if asked.has == has {
                    (MapBody::Same, &[][..])
                } else if state.known.contains(exporter) {
                    (MapBody::Map, &bytes[..])
                } else {
                    // The tests of the first contact write a list with servers.
                    (MapBody::Seeds, &state.list[..])
                };
                done(MapGetAnswer { map: *map, body }, bytes)
            }
            Question::SessionRefresh(_) => {
                let exporter = Exporter::from_bytes(*exporter);
                self.person.refresh(body, &exporter)
            }
            Question::RestoreGet(asked) => {
                let is_known = state.known.contains(exporter);
                let asker = is_known.then(|| self.person.account());
                restore_get(state, &asked, asker)
            }
            Question::PackPut(put) => pack_put(state, &put, body),
            Question::PackCommit(commit) => self.pack_commit(state, &commit),
            Question::ObjectGet(get) => self.object_get(state, &get),
            Question::ObjectDelete(delete) => object_delete(state, delete.space, body),
            Question::ObjectRestore(restore) => object_restore(state, restore.space, body),
            Question::PackCancel(cancel) => {
                let key = u128::from_be_bytes(*cancel.upload.as_bytes());
                let outcome = match state.uploads.remove(&key) {
                    Some(Upload { is_done: false, .. }) => Cancelled::Now,
                    Some(Upload { is_done: true, .. }) => Cancelled::Committed,
                    None => Cancelled::NotThere,
                };
                done(PackCancelAnswer { outcome }, &[])
            }
            Question::ObjectList(list) => object_list(state, &list),
            Question::HeadGet(get) => self.head_get(state, get.space),
            Question::HeadSet(cas) => head_set(state, &cas, body),
            other => panic!("this client does not ask that: {other:?}"),
        }
    }

    fn hello(
        &self,
        state: &mut State,
        hello: &Hello,
        body: &[u8],
        exporter: &[u8; proof::EXPORTER_BYTES],
    ) -> Vec<u8> {
        if hello.caller == Caller::Known {
            let body = HelloBody::decode(body).expect("the body of a hello");
            if !self
                .person
                .is_proven(&body, &Exporter::from_bytes(*exporter))
            {
                return refused(
                    Forbidden {
                        why: WhyForbidden::NotProven,
                    },
                    &[],
                );
            }
            state.known.insert(*exporter);
        }
        let answer = HelloAnswer {
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map: state.map.as_ref().map_or(some_map(1), |(map, _)| *map),
            load: Load::Free,
            smallest: ClientVersion::new(0, 0, 1),
            stand: Setting::Unset,
        };
        done(answer, &[])
    }

    fn object_get(&self, state: &State, get: &ObjectGet) -> Vec<u8> {
        let name = match &get.object {
            Wanted::Pack { id } => ObjectName::Pack { id: *id },
            Wanted::Repository { name } => ObjectName::Repository { name: name.clone() },
            Wanted::Drop { .. } => return refused(missing(Missing::Object), &[]),
            Wanted::Restore { number } => {
                let own_team = RowName::Chain(ChainId::team_log(self.person.account()));
                let is_shown = |row: &RowName| {
                    *row == own_team
                        || *row == RowName::Log(get.space)
                        || *row == RowName::Chain(ChainId::space(get.space))
                };
                let document = match state.notices.get(&(get.space, *number)) {
                    Some(document) => document.clone(),
                    None => match state.announced.get(number) {
                        Some(announced) => announced.shown(is_shown),
                        None => return refused(missing(Missing::Restore), &[]),
                    },
                };
                let hash = azlin_content::pack::pack_name(&document);
                return part_of(&document, hash, get);
            }
        };
        if state.late.contains(&self.index) {
            return self.lagging(state);
        }
        let object = state.objects.get(&(get.space, name));
        let Some(object) = object else {
            return refused(
                NotFound {
                    what: Missing::Object,
                },
                &[],
            );
        };
        part_of(&object.bytes, object.hash, get)
    }

    /// "I have not come as far, ask that one."
    fn lagging(&self, state: &State) -> Vec<u8> {
        let node = self.ids.lock().unwrap()[state.leader];
        let node = azlin_wire::ids::NodeId::from_bytes(bytes_of(&node));
        let leader = Leader::Node { node };
        refused(Lagging { leader }, &[])
    }

    fn head_get(&self, state: &State, space: SpaceId) -> Vec<u8> {
        let of_a_head = |head: &Head, seen| {
            let (head, value) = shown(head);
            let signed = Setting::Unset;
            done(HeadGetAnswer { head, seen, signed }, &value)
        };
        if let Some(head) = state.lies.get(&self.index) {
            return of_a_head(head, Seen::Leader);
        }
        if state.late.contains(&self.index) {
            return self.lagging(state);
        }
        let seen = if state.leader == self.index {
            Seen::Leader
        } else {
            Seen::MaybeOld
        };
        if let Some(head) = state.heads.get(&space) {
            return of_a_head(head, seen);
        }
        let restores = state.last_restore_of(space);
        let signed = if state.signs_nothing {
            Setting::Unset
        } else {
            let log = SpaceLog::Never { restores };
            let time = state.time_of(self.index);
            Setting::Is(state.group.says_head(space, log, time))
        };
        let head = HeadNow::Never { restores };
        done(HeadGetAnswer { head, seen, signed }, &[])
    }

    fn pack_commit(&self, state: &mut State, commit: &PackCommit) -> Vec<u8> {
        let key = u128::from_be_bytes(*commit.upload.as_bytes());
        let Some(upload) = state.uploads.get_mut(&key) else {
            return refused(missing(Missing::Upload), &[]);
        };
        assert_eq!(upload.space, commit.space);
        assert_eq!(upload.class, commit.name.class());
        if let ObjectName::Pack { id } = &commit.name {
            assert_eq!(*id, upload.pack);
        }
        let object = Named {
            name: commit.name.clone(),
            hash: upload.hash,
        };
        let place = (commit.space, commit.name.clone());
        let again = match state.objects.get(&place) {
            // The same bytes again have the same answer again, with new receipts.
            Some(there) if there.hash == upload.hash => Again::Already,
            Some(there) => {
                let with = refuse::Lost::OtherBytes { hash: there.hash };
                return refused(Conflict { with }, &[]);
            }
            None => {
                let object = Object {
                    bytes: upload.bytes.clone(),
                    hash: upload.hash,
                };
                state.objects.insert(place, object);
                state.commits.push(commit.name.clone());
                Again::Now
            }
        };
        upload.is_done = true;
        let answer = PackCommitAnswer {
            again,
            time: NOW,
            pieces: ON_ONE_SERVER,
        };
        let receipts = match &state.map {
            Some((map, _)) => self.receipts(commit.space, object, *map),
            None => Vec::new(),
        };
        done(answer, &receipts)
    }

    /// The receipt of this node for all six parts of an object.
    fn receipts(&self, space: SpaceId, object: Named, map: MapMark) -> Vec<u8> {
        let node = NodeId::of(&self.keys.verify_keys());
        let parts = (0..6).map(|part| ShardPlace::new(part).unwrap());
        let text = ReceiptText {
            node: azlin_wire::ids::NodeId::from_bytes(bytes_of(&node)),
            space,
            name: object.name,
            hash: object.hash,
            parts: List::new(parts.collect()).unwrap(),
            map,
            time: NOW,
        };
        let bytes = text.encode().unwrap();
        let signatures = self.key.sign(&PACK_RECEIPT_V1, &bytes, &mut Random);
        let receipt = PackReceipt {
            text,
            signatures: Signatures::new(signatures.unwrap().as_bytes().to_vec()).unwrap(),
            public: PublicKey::new(self.key.public().to_bytes()).unwrap(),
        };
        let receipts = List::new(vec![receipt]).unwrap();
        PackReceipts { receipts }.encode().unwrap()
    }
}

/// All parts of an object lie on the one node that took it.
const ON_ONE_SERVER: Pieces = Pieces::Home {
    may_lose: MayLose::NoServer,
};

const fn missing(what: Missing) -> NotFound {
    NotFound { what }
}

/// The part of an object that was asked for.
fn part_of(bytes: &[u8], hash: PackName, get: &ObjectGet) -> Vec<u8> {
    let from = (get.from.get() as usize).min(bytes.len());
    let part = match get.much {
        HowMuch::ToTheEnd => &bytes[from..],
        HowMuch::Bytes { count } => {
            let end = bytes.len().min(from + count.get() as usize);
            &bytes[from..end]
        }
    };
    let answer = ObjectGetAnswer {
        whole: ReadLength::new(bytes.len() as u64).unwrap(),
        hash,
        length: ReadBytes::new(part.len() as u64).unwrap(),
    };
    done(answer, part)
}

/// The 48 bytes of an id, which is written with two digits for each.
fn bytes_of(id: &NodeId) -> [u8; 48] {
    let text = id.to_string();
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

/// The head of a space with its value.
fn now(state: &State, space: SpaceId) -> (HeadNow, Vec<u8>) {
    let restores = state.last_restore_of(space);
    match state.heads.get(&space) {
        None => (HeadNow::Never { restores }, Vec::new()),
        Some(head) => shown(head),
    }
}

/// How a node shows a head.
fn shown(head: &Head) -> (HeadNow, Vec<u8>) {
    let now = HeadNow::At {
        number: head.number,
        hash: head.value.hash(),
        restores: head.restores,
    };
    (now, head.value.as_bytes().to_vec())
}

fn pack_put(state: &mut State, put: &PackPut, body: &[u8]) -> Vec<u8> {
    match &state.map {
        Some((map, _)) if put.map != *map => return refused(MapStale { map: *map }, &[]),
        Some(_) | None => {}
    }
    if state.full && put.class == ObjectClass::Pack {
        return refused(
            QuotaExceeded {
                line: QuotaLine::Storage,
                used: Amount::of(10),
                limit: Amount::of(10),
            },
            &[],
        );
    }
    assert_eq!(
        azlin_content::pack::pack_name(body),
        put.hash,
        "the bytes of this pack"
    );
    let number = state.next_upload;
    state.next_upload += 1;
    let upload = Upload {
        space: put.space,
        pack: put.pack,
        class: put.class,
        hash: put.hash,
        bytes: body.to_vec(),
        is_done: false,
    };
    state.uploads.insert(number, upload);
    let upload = UploadId::from_bytes(number.to_be_bytes());
    done(
        PackPutAnswer {
            upload,
            kept: Kept::All,
        },
        &[],
    )
}

/// The signed order in the body of a question, with the objects that it names.
fn order_of(body: &[u8]) -> (SignedRecord, Vec<Named>) {
    let record = Record::decode(body).expect("a record");
    let signatures = record.signatures.as_bytes().to_vec();
    let passkeys = record.passkeys.into_vec();
    let record = SignedRecord::read(record.text.as_bytes(), signatures, passkeys);
    let record = record.expect("the text of a record");
    let names = match &record.text().what {
        What::Order(Order::Delete { names } | Order::Back { names }) => names.clone(),
        other => panic!("this storage does not know this order: {other:?}"),
    };
    (record, names)
}

/// Notes an order. The same one a second time is no second order.
fn noted(state: &mut State, order: SignedRecord) -> Again {
    if state.orders.contains(&order) {
        return Again::Already;
    }
    state.orders.push(order);
    Again::Now
}

/// Hides objects. For thirty days they can come back.
fn object_delete(state: &mut State, space: SpaceId, body: &[u8]) -> Vec<u8> {
    let (order, names) = order_of(body);
    assert_eq!(order.text().space, space);
    let outcomes = names.into_iter().map(|Named { name, hash }| {
        let place = (space, name);
        match state.objects.get(&place).or(state.hidden.get(&place)) {
            None => Deleted::NotThere,
            Some(there) if there.hash != hash => Deleted::Changed { hash: there.hash },
            Some(_) => {
                if let Some(object) = state.objects.remove(&place) {
                    state.hidden.insert(place, object);
                }
                Deleted::Gone
            }
        }
    });
    let outcomes = List::new(outcomes.collect()).unwrap();
    let again = noted(state, order);
    let body = Deletions { outcomes }.encode().unwrap();
    done(ObjectDeleteAnswer { again }, &body)
}

/// The record of a restore, and of its rows the one of the team log of whoever asks.
fn restore_get(state: &State, asked: &RestoreGet, asker: Option<AccountId>) -> Vec<u8> {
    let whose = match (asked.of, asker) {
        (WhoseRow::Own, asker) => asker,
        (WhoseRow::InSpace { account, .. }, Some(_)) => Some(account),
        (WhoseRow::InSpace { .. }, None) => {
            let why = WhyForbidden::Stranger;
            return refused(Forbidden { why }, &[]);
        }
    };
    let announced = match asked.number {
        Setting::Is(number) => state.announced.get(&number),
        Setting::Unset => state.announced.values().next_back(),
    };
    match announced {
        Some(announced) => {
            let found = RestoreFound::Here;
            let team = whose.map(|account| RowName::Chain(ChainId::team_log(account)));
            let document = announced.shown(|row| Some(*row) == team);
            done(RestoreGetAnswer { found }, &document)
        }
        None => {
            let found = RestoreFound::NotThere;
            done(RestoreGetAnswer { found }, &[])
        }
    }
}

/// Brings hidden objects back.
fn object_restore(state: &mut State, space: SpaceId, body: &[u8]) -> Vec<u8> {
    let (order, names) = order_of(body);
    assert_eq!(order.text().space, space);
    let outcomes = names.into_iter().map(|Named { name, .. }| {
        let place = (space, name);
        if let Some(object) = state.hidden.remove(&place) {
            state.objects.insert(place.clone(), object);
        }
        match state.objects.get(&place) {
            Some(_) => Returned::There,
            None => Returned::NotThere,
        }
    });
    let outcomes = List::new(outcomes.collect()).unwrap();
    let again = noted(state, order);
    let body = Returns { outcomes }.encode().unwrap();
    done(ObjectRestoreAnswer { again }, &body)
}

fn object_list(state: &State, list: &ObjectList) -> Vec<u8> {
    let after = match &list.after {
        After::Start => None,
        After::Name { name } => Some(name),
    };
    let (of, hidden_until) = match list.which {
        WhichObjects::There => (&state.objects, Setting::Unset),
        WhichObjects::Hidden => (&state.hidden, Setting::Is(later(Span::days(30)))),
    };
    let mut objects: Vec<Listed> = of
        .iter()
        .filter(|((space, name), _)| *space == list.space && name.class() == list.class)
        .filter(|((_, name), _)| after.is_none_or(|after| name > after))
        .filter(|((_, name), _)| !state.unlisted.contains(name))
        .map(|((_, name), object)| Listed {
            name: name.clone(),
            length: ObjectLength::new(object.bytes.len() as u64).unwrap(),
            hash: object.hash,
            time: NOW,
            hidden_until: hidden_until.clone(),
            needed: Needed::Free,
        })
        .collect();
    let most = list.most.get() as usize;
    let rest = if objects.len() > most {
        Rest::More
    } else {
        Rest::End
    };
    objects.truncate(most);
    let objects = Objects {
        objects: List::new(objects).unwrap(),
    };
    done(ObjectListAnswer { rest }, &objects.encode().unwrap())
}

fn head_set(state: &mut State, cas: &HeadSet, body: &[u8]) -> Vec<u8> {
    let (head, value) = now(state, cas.space);
    let number = match (cas.expected, head) {
        // Also after a restore to a copy in which the space was empty.
        (Expected::Never, HeadNow::Never { .. }) => HeadNumber::FIRST,
        (
            Expected::Head { number, hash },
            HeadNow::At {
                number: there,
                hash: that,
                ..
            },
        ) if number == there && hash == that => there.next().unwrap(),
        (Expected::Never | Expected::Head { .. }, _) => {
            let with = refuse::Lost::Head { head };
            return refused(Conflict { with }, &value);
        }
    };
    // After the head, as the server does it: an entry that has arrived is told as the head that won.
    if cas.key_epoch != state.key {
        let with = refuse::Lost::KeyEpoch { epoch: state.key };
        return refused(Conflict { with }, &[]);
    }
    let new = NewHead::read(body).expect("a new head");
    let is_there = |object: &Named| {
        let there = state.objects.get(&(cas.space, object.name.clone()));
        there.is_some_and(|there| there.hash == object.hash)
    };
    let needs = new.needs.into_vec();
    let lacks: Vec<ObjectName> = needs
        .into_iter()
        .filter(|object| !is_there(object))
        .map(|object| object.name)
        .collect();
    if !lacks.is_empty() {
        let names = List::new(lacks).unwrap();
        let names = ObjectNames { names }.write().unwrap();
        return refused(missing(Missing::Object), &names);
    }
    let value = HeadValue::new(new.entry.as_bytes().to_vec());
    let hash = value.hash();
    let restores = state.last_restore_of(cas.space);
    let head = Head {
        number,
        value,
        restores,
    };
    state.heads.insert(cas.space, head);
    state.moves += 1;
    let answer = HeadSetAnswer {
        again: Again::Now,
        number,
        hash,
        time: NOW,
        pieces: ON_ONE_SERVER,
    };
    done(answer, &[])
}
