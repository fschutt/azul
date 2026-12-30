//! A storage for the tests: nodes in this process that speak azlin/1 over real QUIC and keep
//! everything in memory.
//!
//! It is no copy of the server. It does what the protocol says in the shortest way, counts what
//! counted, and does what no honest server does when a test asks for it: it loses an answer, comes
//! late, or lies.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use azlin_chain::{LogEnd, RestoreNotice, RestoreRow, RestoreRows, RestoreSig, RestoreSigner};
use azlin_client::{Anchors, NodeAt, NodeId};
use azlin_cluster_map::{
    fixture,
    keys::MapKey,
    map::Rule,
    names::{LinkId, MapHash},
    open::SignedMap,
};
use azlin_content::{PackId, PackName};
use azlin_contract::native::{RequestPrefix, Verb, REQUEST_PREFIX_BYTES};
use azlin_mesh::{
    proof::{self, Part},
    NetworkKind, SUITE,
};
use azlin_regbase::{Challenge, ClientVersion, Exporter, Features, LeaderTime};
use azlin_seams::{Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_sync_node::HeadValue;
use azlin_wire::{
    head::Header,
    ids::{HeadNumber, MapEpoch, ObjectName, ObjectVersion, UploadId},
    question::{Answer, Answered, Question},
    refuse::{
        self, Conflict, Forbidden, Lagging, Leader, MapStale, Missing, NotFound, QuotaExceeded,
        QuotaLine, Refusal, RetryAfter, WhyForbidden, WhyWait,
    },
    values::{Amount, List, NodeTime, ObjectLength, ReadBytes, ReadLength, Wait},
    verbs::*,
};
use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};
use noq::{crypto::rustls::QuicServerConfig, Connection, Incoming, RecvStream, SendStream, VarInt};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    server::AlwaysResolvesServerRawPublicKeys,
    sign::CertifiedKey,
};

use super::person::Person;

/// What happens to the next question with a verb, instead of an ordinary answer.
#[derive(Clone, Debug)]
pub enum Fate {
    /// Nothing special. For a test that means the question after the next one.
    AsAlways,
    /// It never arrives.
    QuestionLost,
    /// The node does what was asked, and nobody hears of it.
    AnswerLost,
    /// The node reads it and says nothing, for as long as the connection lasts.
    Silence,
    /// Only for `head_set`: it is stuck on the way, and arrives right before the next one does.
    Late,
    Refused(Refusal),
    /// The node says these bytes and does nothing.
    Says(Vec<u8>),
}

impl Fate {
    /// The node gives this answer and does nothing.
    pub fn says(answer: impl Answer) -> Fate {
        Fate::Says(done(answer, &[]))
    }
}

#[derive(Clone, Debug)]
pub struct Object {
    pub bytes: Vec<u8>,
    pub hash: PackName,
    pub version: ObjectVersion,
}

#[derive(Clone, Debug)]
pub struct Head {
    pub number: HeadNumber,
    pub value: HeadValue,
    pub restores: RestoreEpoch,
}

struct Upload {
    space: SpaceId,
    pack: PackId,
    class: ObjectClass,
    hash: PackName,
    bytes: Vec<u8>,
    done: Option<ObjectVersion>,
}

/// What the nodes of a storage share.
pub struct State {
    pub map: Option<(MapEpoch, Vec<u8>)>,
    pub objects: BTreeMap<(SpaceId, ObjectName), Object>,
    pub heads: BTreeMap<SpaceId, Head>,
    /// The restore that set a space back to a copy. A space that is not here was never set back.
    pub restores: BTreeMap<SpaceId, RestoreEpoch>,
    /// The notices of restores, as documents.
    pub notices: BTreeMap<(SpaceId, RestoreEpoch), Vec<u8>>,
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
    /// The node that leads.
    pub leader: usize,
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
        self.uploads.retain(|_, upload| upload.done.is_some());
    }

    pub fn open_uploads(&self) -> usize {
        self.uploads
            .values()
            .filter(|upload| upload.done.is_none())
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
    keys: SigningKeys,
    proving: Proving,
    person: Person,
    state: Arc<Mutex<State>>,
}

impl Storage {
    /// Starts so many nodes. They have a signed map with all of them.
    pub fn start(nodes: usize) -> Storage {
        let mut storage = Storage::without_map();
        for _ in 0..nodes {
            storage.add_node(Proving::Honestly);
        }
        storage.publish_map(1);
        storage
    }

    pub fn without_map() -> Storage {
        Storage {
            state: Arc::new(Mutex::new(State {
                map: None,
                objects: BTreeMap::new(),
                heads: BTreeMap::new(),
                restores: BTreeMap::new(),
                notices: BTreeMap::new(),
                full: false,
                key: Epoch::new(1).unwrap(),
                uploads: BTreeMap::new(),
                next_upload: 1,
                commits: Vec::new(),
                moves: 0,
                asked: Vec::new(),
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
                leader: 0,
            })),
            ids: Arc::new(Mutex::new(Vec::new())),
            nodes: Vec::new(),
            person: Person::new(),
        }
    }

    /// One node more, with keys of its own. Says its id and its address.
    pub fn add_node(&mut self, proving: Proving) -> NodeAt {
        let (public, keys) = sig_keygen(SUITE, &mut OsRng).unwrap();
        let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let endpoint = noq::Endpoint::server(server_config(), any).unwrap();
        let at = NodeAt {
            id: NodeId::of(&public),
            address: endpoint.local_addr().unwrap(),
        };
        let node = Arc::new(Node {
            index: self.nodes.len(),
            ids: Arc::clone(&self.ids),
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
        let map = self.signed_map(key, epoch);
        self.state().map = Some((epoch, map));
    }

    /// The operator says with these keys that the storage was set back to a copy, and that the log of
    /// this space ends there with `end`.
    pub fn announce(&self, keys: &[MapKey], number: u64, space: SpaceId, end: LogEnd) {
        let number = RestoreEpoch::new(number);
        let rows = RestoreRows::new([RestoreRow::Log { space, end }]).unwrap();
        let mut record = rows.record(number, time()).unwrap();
        let signed = record.signed_bytes();
        let signature = |key: &MapKey| RestoreSig {
            by: RestoreSigner::MapKey,
            key: Hash48::from_bytes(*key.public().map_key_id().bytes()),
            sig: key.sign_restore(&signed).unwrap(),
        };
        record.signatures = keys.iter().map(signature).collect();
        let rows = rows.show(|_| true).unwrap();
        let document = SignedRestore::try_from(RestoreNotice { record, rows }).unwrap();
        let bytes = document.encode().unwrap();
        self.state().notices.insert((space, number), bytes);
    }

    pub fn signed_map(&self, key: &MapKey, epoch: MapEpoch) -> Vec<u8> {
        let mut map = fixture::first(CLUSTER, Rule::ONE_SERVER, 0);
        map.epoch = epoch.get();
        map.dcs.push(fixture::dc(1));
        let taken_out = self.state().taken_out.clone();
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
            map.prev = MapHash::from_bytes([7; 48]);
        }
        let row = key.sign(&map).expect("signs");
        SignedMap::of(&row, &fixture::vouched(key, 0))
            .to_bytes()
            .expect("bytes")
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
    let bytes = receive.read_to_end(64 << 20).await.ok()?;
    let prefix = RequestPrefix::parse(&bytes).expect("a prefix");
    let (header, body) = bytes[REQUEST_PREFIX_BYTES..].split_at(prefix.header_len as usize);
    let question = Question::decode(prefix.verb, header).expect("a question");
    question
        .body()
        .fits(body.len() as u64)
        .expect("the body of this question");
    let answer = {
        let mut state = node.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.asked.push((node.index, prefix.verb));
        state.heard += bytes.len();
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
            Some(Fate::AnswerLost) => {
                node.reply(&mut state, question, body, &exporter);
                Said::Cut
            }
            Some(Fate::AsAlways) | None => {
                Said::This(node.reply(&mut state, question, body, &exporter))
            }
        }
    };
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

fn time() -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000)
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
            Question::Ping(_) => done(
                PingAnswer {
                    load: Load::Free,
                    says: NodeSays::Alive,
                },
                &[],
            ),
            Question::MapGet(map) => {
                let Some((epoch, bytes)) = &state.map else {
                    return refused(
                        NotFound {
                            what: Missing::Object,
                        },
                        &[],
                    );
                };
                match map.has {
                    HasMap::Epoch { epoch: has } if has == *epoch => done(
                        MapGetAnswer {
                            epoch: *epoch,
                            body: MapBody::Same,
                        },
                        &[],
                    ),
                    _ => done(
                        MapGetAnswer {
                            epoch: *epoch,
                            body: MapBody::Map,
                        },
                        bytes,
                    ),
                }
            }
            Question::SessionRefresh(_) => self.person.refresh(body),
            Question::PackPut(put) => pack_put(state, &put, body),
            Question::PackCommit(commit) => pack_commit(state, &commit),
            Question::ObjectGet(get) => self.object_get(state, &get),
            Question::ObjectDelete(delete) => {
                let names = ObjectDeleteBody::decode(body)
                    .expect("the names")
                    .names
                    .into_vec();
                let outcomes = names.into_iter().map(|name| {
                    match state.objects.remove(&(delete.space, name)) {
                        Some(_) => Deleted::Gone,
                        None => Deleted::NotThere,
                    }
                });
                let outcomes = List::new(outcomes.collect()).unwrap();
                done(
                    ObjectDeleteAnswer {},
                    &Deletions { outcomes }.encode().unwrap(),
                )
            }
            Question::PackCancel(cancel) => {
                let key = u128::from_be_bytes(*cancel.upload.as_bytes());
                let outcome = match state.uploads.remove(&key) {
                    Some(Upload { done: None, .. }) => Cancelled::Now,
                    Some(Upload { done: Some(_), .. }) => Cancelled::Committed,
                    None => Cancelled::NotThere,
                };
                done(PackCancelAnswer { outcome }, &[])
            }
            Question::ObjectList(list) => object_list(state, &list),
            Question::HeadGet(get) => self.head_get(state, &get),
            Question::HeadSet(cas) => head_set(state, &cas, body),
            other => panic!("this client does not ask that: {other:?}"),
        }
    }

    fn hello(
        &self,
        state: &State,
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
        }
        let answer = HelloAnswer {
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map: state
                .map
                .as_ref()
                .map_or(MapEpoch::FIRST, |(epoch, _)| *epoch),
            time: NodeTime::new(1_800_000_000).unwrap(),
            load: Load::Free,
            smallest: ClientVersion::new(0, 0, 1),
            challenge: CHALLENGE,
        };
        done(answer, &[])
    }

    fn object_get(&self, state: &State, get: &ObjectGet) -> Vec<u8> {
        let name = match &get.object {
            Wanted::Pack { id } => ObjectName::Pack { id: *id },
            Wanted::Repository { name } => ObjectName::Repository { name: name.clone() },
            Wanted::Drop { .. } => return refused(missing(Missing::Object), &[]),
            Wanted::Restore { number } => {
                let Some(document) = state.notices.get(&(get.space, *number)) else {
                    return refused(missing(Missing::Restore), &[]);
                };
                let hash = azlin_content::pack::pack_name(document);
                return part_of(document, hash, ObjectVersion::FIRST, get);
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
        part_of(&object.bytes, object.hash, object.version, get)
    }

    /// "I have not come as far, ask that one."
    fn lagging(&self, state: &State) -> Vec<u8> {
        let node = self.ids.lock().unwrap()[state.leader];
        let node = azlin_wire::ids::NodeId::from_bytes(bytes_of(&node));
        let leader = Leader::Node { node };
        refused(Lagging { leader }, &[])
    }

    fn head_get(&self, state: &State, get: &HeadGet) -> Vec<u8> {
        if let Some(head) = state.lies.get(&self.index) {
            let (head, value) = shown(head);
            let seen = Seen::Leader;
            return done(HeadGetAnswer { head, seen }, &value);
        }
        if state.late.contains(&self.index) {
            return self.lagging(state);
        }
        let seen = if state.leader == self.index {
            Seen::Leader
        } else {
            Seen::MaybeOld
        };
        let (head, value) = now(state, get.space);
        done(HeadGetAnswer { head, seen }, &value)
    }
}

const fn missing(what: Missing) -> NotFound {
    NotFound { what }
}

/// The part of an object that was asked for.
fn part_of(bytes: &[u8], hash: PackName, version: ObjectVersion, get: &ObjectGet) -> Vec<u8> {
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
        version,
        length: ReadBytes::new(part.len() as u64).unwrap(),
    };
    done(answer, part)
}

/// The 48 bytes of an id, which is written with two digits for each.
fn bytes_of(id: &NodeId) -> [u8; 48] {
    let text = id.to_string();
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

/// The challenge of every connection here.
pub const CHALLENGE: Challenge = Challenge::from_bytes([9; 16]);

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
        Some((epoch, _)) if put.map != *epoch => return refused(MapStale { epoch: *epoch }, &[]),
        _ => {}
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
        done: None,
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

fn pack_commit(state: &mut State, commit: &PackCommit) -> Vec<u8> {
    let key = u128::from_be_bytes(*commit.upload.as_bytes());
    let Some(upload) = state.uploads.get_mut(&key) else {
        return refused(
            NotFound {
                what: Missing::Upload,
            },
            &[],
        );
    };
    assert_eq!(upload.space, commit.space);
    assert_eq!(upload.class, commit.name.class());
    if let ObjectName::Pack { id } = &commit.name {
        assert_eq!(*id, upload.pack);
    }
    // The same upload again has the same answer again.
    if let Some(version) = upload.done {
        return done(
            PackCommitAnswer {
                version,
                time: time(),
            },
            &[],
        );
    }
    let name = (commit.space, commit.name.clone());
    if let Some(there) = state.objects.get(&name) {
        let with = refuse::Lost::Version {
            version: there.version,
        };
        return refused(Conflict { with }, &[]);
    }
    let version = ObjectVersion::FIRST;
    upload.done = Some(version);
    let object = Object {
        bytes: upload.bytes.clone(),
        hash: upload.hash,
        version,
    };
    state.objects.insert(name, object);
    state.commits.push(commit.name.clone());
    done(
        PackCommitAnswer {
            version,
            time: time(),
        },
        &[],
    )
}

fn object_list(state: &State, list: &ObjectList) -> Vec<u8> {
    let after = match &list.after {
        After::Start => None,
        After::Name { name } => Some(name),
    };
    let mut objects: Vec<Listed> = state
        .objects
        .iter()
        .filter(|((space, name), _)| *space == list.space && name.class() == list.class)
        .filter(|((_, name), _)| after.is_none_or(|after| name > after))
        .filter(|((_, name), _)| !state.unlisted.contains(name))
        .map(|((_, name), object)| Listed {
            name: name.clone(),
            length: ObjectLength::new(object.bytes.len() as u64).unwrap(),
            version: object.version,
            time: time(),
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
        (Expected::Never, HeadNow::Never { .. }) => HeadNumber::FIRST,
        (
            Expected::Head { number, hash },
            HeadNow::At {
                number: there,
                hash: that,
                ..
            },
        ) if number == there && hash == that => there.next().unwrap(),
        _ => {
            return refused(
                Conflict {
                    with: refuse::Lost::Head { head },
                },
                &value,
            )
        }
    };
    // After the head, as the server does it: an entry that has arrived is told as the head that won.
    if cas.key_epoch != state.key {
        let with = refuse::Lost::KeyEpoch { epoch: state.key };
        return refused(Conflict { with }, &[]);
    }
    let value = HeadValue::new(body.to_vec());
    let hash = value.hash();
    let restores = state.last_restore_of(cas.space);
    state.heads.insert(
        cas.space,
        Head {
            number,
            value,
            restores,
        },
    );
    state.moves += 1;
    done(
        HeadSetAnswer {
            number,
            hash,
            restores,
            time: time(),
        },
        &[],
    )
}
