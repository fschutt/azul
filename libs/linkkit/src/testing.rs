//! A storage with one link, for the tests of whoever opens links: of this crate, of the page and of the apps.
//!
//! It answers the bytes of a question with the bytes of an answer, as a server does. The rules of a link stand in
//! `azlin-links` and are not in here: a test says with [`Storage::says`] what the storage says next.
//!
//! ```text
//! let mut storage = Storage::new(&[("a.txt", b"hello")], None, None, PIECE, &mut entropy);
//! let mut visit = Visit::new(storage.link("https://open.example.org"), Program::App);
//! storage.drive(&mut visit);      // now it shows the front
//! ```

use std::collections::{BTreeMap, VecDeque};

use azlin_cbor::Value;
use azlin_cluster_map::{
    address::StorageAddress,
    names::{LinkId, RootId},
};
use azlin_content::{
    pack::{pack_name, AddOutcome, PackBuilder, PackError, PackGeometry, Padding, SealKey},
    pointer::TransformRef,
    seal_chunk, ChunkLen, ChunkMeta, ChunkRef, Codec, CodecError, CompressPolicy, Compressed,
    Compressor, FileSize, KChunk, PackClass, PackId, StoredOnly,
};
use azlin_contract::native::{RequestFrame, Verb};
use azlin_keys::{Entropy, Epoch, Secret, SpaceId};
use azlin_linkpass::{register, Record};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    new_key_suite, ClientVersion, Features, LeaderTime, MapEpoch, MapHash, MapMark, RequestId,
    SealPublic,
};
use azlin_wire::{
    head::Header as _,
    ids::{DeviceToken, LoginId, ObjectName},
    question::{Answer, Answered, Question as Any},
    refuse::{Forbidden, Missing, NotFound, Refusal, WhyForbidden},
    values::{CredentialBytes, Envelope, GuessesLeft, ReadBytes, ReadLength, Setting, Switch},
    verbs::{
        AskedLink, Audience, Caller, HelloAnswer, HelloBody, HowMuch, LinkCreate, LinkFace,
        LinkKind, LinkLogin, LinkLoginAnswer, LinkOpened, LinkOptions, LinkParts, LinkResolve,
        LinkResolveAnswer, LinkStep, Load, LoginOutcome, LoginStep, NodeLimits, ObjectGet,
        ObjectGetAnswer, OpenLink, Wanted,
    },
};
use azul_crypto::{
    hash::blake3_256, kem::kem_keygen_from_seed, pwhash::KdfCost, rng::testing::SeqRng, Policy,
};
use zeroize::Zeroizing;

use crate::{
    list::{SharedFile, SharedList, Source, Unpack, Unreadable},
    make::plain,
    open_key,
    request::SendTo,
    text::{seal_message, seal_title},
    visit::{Heard, Next, Over, Question, Visit},
    LinkUrl,
};

/// The space of the storage.
pub const SPACE: SpaceId = SpaceId::from_bytes([9; 16]);
/// A length for the pieces, with which a file of a test has several.
pub const PIECE: usize = 1000;
/// The key in the link.
pub const KEY: [u8; 32] = [7; 32];
/// The time in every answer that has one.
pub const NOON: LeaderTime = LeaderTime::from_secs(1_800_000_000);
/// The number of the device that [`Storage::drive`] gives.
pub const DEVICE: DeviceToken = DeviceToken::from_bytes([5; 16]);
/// These tests are about the way, not about the strength of the hash.
pub(crate) const CHEAP: KdfCost = KdfCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

/// The packs of a storage, by their id.
pub type Packs = BTreeMap<PackId, Vec<u8>>;

/// The packs that are full, and the one that is being filled.
struct Filling<'a> {
    pack: PackBuilder,
    done: Packs,
    entropy: &'a mut dyn Entropy,
    /// For each piece of the pack that is being filled: of which file it is, and what it is.
    open: Vec<(usize, ChunkMeta)>,
    /// The pieces of each file, in their order.
    placed: Vec<Vec<ChunkRef>>,
}

fn new_pack() -> PackBuilder {
    let trailer = SealKey {
        epoch: Epoch::FIRST,
        key: Secret::from_bytes([6; 32]),
    };
    PackBuilder::new(
        SPACE,
        PackClass::Content,
        trailer,
        PackGeometry::DEFAULT,
        Padding::None,
    )
}

impl Filling<'_> {
    fn close(&mut self) {
        let pack = std::mem::replace(&mut self.pack, new_pack())
            .finish(true, self.entropy)
            .expect("a pack with pieces is sealed");
        for (file, meta) in self.open.drain(..) {
            let entry = pack
                .entries()
                .iter()
                .find(|entry| entry.id == meta.id)
                .expect("the pack has its pieces");
            self.placed[file].push(ChunkRef {
                full: meta.full,
                raw_len: meta.raw_len,
                pack: pack.id(),
                offset: entry.offset,
                stored_len: entry.length,
            });
        }
        self.done.insert(pack.id(), pack.into_bytes());
    }
}

/// A list with these files, cut into pieces of `piece` bytes, and the packs in which the pieces lie.
pub fn packed(
    files: &[(&str, &[u8])],
    piece: usize,
    entropy: &mut dyn Entropy,
) -> (SharedList, Packs) {
    let key = KChunk::from_secret(Secret::from_bytes([5; 32]));
    let mut filling = Filling {
        pack: new_pack(),
        done: Packs::new(),
        entropy,
        open: Vec::new(),
        placed: Vec::new(),
    };
    for (file, (_, bytes)) in files.iter().enumerate() {
        filling.placed.push(Vec::new());
        for plain in bytes.chunks(piece) {
            let (meta, blob) =
                seal_chunk(&SPACE, &key, plain, &StoredOnly, CompressPolicy::default())
                    .expect("a piece is sealed");
            if filling.pack.add(meta.id, &blob) == Ok(AddOutcome::Full) {
                filling.close();
            }
            match filling.pack.add(meta.id, &blob) {
                // The same bytes are in it already, of this file or of another one. They lie there once.
                Ok(AddOutcome::Fits) | Err(PackError::DuplicateChunk) => {}
                other => panic!("a piece of a test does not fit: {other:?}"),
            }
            filling.open.push((file, meta));
        }
    }
    if !filling.open.is_empty() {
        filling.close();
    }
    let shared = files.iter().zip(filling.placed);
    let list = SharedList {
        space: SPACE,
        made: 1_800_000_000,
        source: Source::Storage,
        files: shared
            .map(|((name, bytes), chunks)| SharedFile {
                name: (*name).to_string(),
                size: FileSize::new(bytes.len() as u64),
                blake3: blake3_256(bytes),
                transform: None,
                chunks,
            })
            .collect(),
    };
    (list, filling.done)
}

/// [`packed`] with pieces of [`PIECE`] bytes.
pub fn shared(files: &[(&str, &[u8])], entropy: &mut dyn Entropy) -> (SharedList, Packs) {
    packed(files, PIECE, entropy)
}

/// What a test unpacks with: nothing is packed, and the one transform, number 7, turns the bytes around.
#[derive(Clone, Copy, Debug)]
pub struct TurnedAround;

impl Compressor for TurnedAround {
    fn compress(&self, plain: &[u8]) -> Result<Option<Compressed>, CodecError> {
        StoredOnly.compress(plain)
    }

    fn decompress(
        &self,
        codec: Codec,
        stored: &[u8],
        most: ChunkLen,
    ) -> Result<Zeroizing<Vec<u8>>, CodecError> {
        StoredOnly.decompress(codec, stored, most)
    }
}

impl Unpack for TurnedAround {
    fn undo(
        &self,
        transform: &TransformRef,
        pieces: &[u8],
        size: FileSize,
    ) -> Result<Zeroizing<Vec<u8>>, Unreadable> {
        if transform.id != 7 {
            return Err(Unreadable::NotInThisProgram);
        }
        let file: Vec<u8> = pieces.iter().rev().copied().collect();
        if file.len() as u64 == size.get() {
            Ok(Zeroizing::new(file))
        } else {
            Err(Unreadable::Changed)
        }
    }
}

/// A form in which no program of today stores a file. A file of `length` bytes that has it was put there by a later version.
#[must_use]
pub fn form_of_a_later_version(length: usize) -> TransformRef {
    TransformRef {
        id: 0x7f01,
        out_len: FileSize::new(length as u64),
        params: Value::Null,
    }
}

/// The id of the link.
#[must_use]
pub fn id() -> PublicLinkId {
    "abcdefghijkl".parse().expect("an id")
}

/// The address of a storage that the apps do not know.
#[must_use]
pub fn elsewhere() -> StorageAddress {
    let (key, root) = (LinkId::from_bytes([3; 48]), RootId::from_bytes([4; 48]));
    let at = "203.0.113.7:12611".parse().expect("an address");
    StorageAddress::new(at, key, root).expect("a server")
}

/// The credential number `number` of the link.
#[must_use]
pub fn credential(number: u8) -> CredentialBytes {
    CredentialBytes::new(vec![number; 40]).expect("a short credential")
}

/// The name of the list number `number`.
#[must_use]
pub fn manifest(number: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([number; 16]),
    }
}

/// The file request number `number`, with a key of its own.
#[must_use]
pub fn send_to(number: u8) -> SendTo {
    let (key, _) = kem_keygen_from_seed(new_key_suite(), &[number; 32]).expect("a key");
    SendTo {
        request: RequestId::from_bytes([number; 16]),
        key: SealPublic::new(key.suite, key.bytes).expect("a public key"),
    }
}

/// An answer as it goes over the network.
pub fn done<A: Answer>(answer: A, body: &[u8]) -> Vec<u8> {
    let mut bytes = Answered::Done(answer).start().expect("an answer");
    bytes.extend_from_slice(body);
    bytes
}

/// A refusal looks the same for every question.
#[must_use]
pub fn refused(refusal: Refusal) -> Vec<u8> {
    Answered::<LinkResolveAnswer>::Refused(refusal)
        .start()
        .expect("a refusal")
}

fn too_old() -> Vec<u8> {
    let why = WhyForbidden::Expired;
    refused(Forbidden { why }.into())
}

/// A connection to the [`Storage`] that has only bytes. The first question on it is a `hello`.
#[derive(Debug, Default)]
pub struct Connection {
    over: Option<Over>,
}

/// A storage with one link, as far as a visitor sees it.
#[derive(Debug)]
pub struct Storage {
    /// What stands in front of the link.
    pub face: LinkFace,
    /// What the link opens. The credential in it is the newest one.
    pub open: OpenLink,
    password: Option<Record>,
    /// Whether the password was right on the connection of the stranger.
    pub proven: bool,
    /// The newest credential. Older ones are over.
    pub credentials: u8,
    /// The sealed list.
    pub list: Vec<u8>,
    /// The packs with the files.
    pub packs: Packs,
    /// Whether it counts devices and asks each one for its number.
    pub counts_devices: bool,
    /// Whether the link is in this storage. Example: the page of Azlin gets a link of a company that has servers of its own.
    pub knows_link: bool,
    /// What it says to the next `link_resolve` in place of what it should.
    pub says: VecDeque<LinkOpened>,
    /// The same for `link_login`.
    pub login_says: VecDeque<LoginOutcome>,
    /// What it was asked.
    pub verbs: Vec<Verb>,
    /// The step of each `link_resolve`.
    pub steps: Vec<LinkStep>,
    /// How each question came.
    pub over: Vec<Over>,
}

impl Storage {
    /// A storage whose link shows `files`, cut into pieces of `piece` bytes. It opens with `password` when there is one,
    /// and with the key `person` of a person.
    pub fn new(
        files: &[(&str, &[u8])],
        password: Option<&str>,
        person: Option<&[u8; 32]>,
        piece: usize,
        entropy: &mut dyn Entropy,
    ) -> Storage {
        let made = password.map(|password| {
            let policy = Policy::strongest();
            register(&policy, password, &KEY, CHEAP, &mut SeqRng::counting(3, 64))
                .expect("a password")
        });
        let of_password = made.as_ref().map(|(_, answer)| &*answer.open_key);
        let key = open_key(&KEY, of_password, person).expect("a key");
        let (list, packs) = packed(files, piece, entropy);
        let title = Setting::Is(seal_title(&key, "Offer", entropy).expect("a title"));
        let message = Setting::Is(seal_message(&key, "Hello Ben", entropy).expect("a message"));
        let envelope = person.map(|_| Envelope::new(vec![1, 2, 3]).expect("an envelope"));
        let ask = LinkCreate {
            link: id(),
            space: SPACE,
            kind: LinkKind::FolderSnapshot,
            manifest: manifest(1),
            options: LinkOptions {
                title,
                message,
                ..plain(Audience::Anyone)
            },
            request: Setting::Unset,
            comments: Setting::Unset,
        };
        let list = list.seal(&key, entropy).expect("a list").into_bytes();
        Storage::holds(ask, made.map(|(record, _)| record), envelope, list, packs)
    }

    /// The storage after a `link_create` with this question and this body. Its visitor is the first one of the named people.
    #[must_use]
    pub fn after(ask: LinkCreate, parts: &LinkParts, list: Vec<u8>, packs: Packs) -> Storage {
        let password = match &parts.password {
            Setting::Is(record) => Some(Record::from_bytes(record.as_bytes()).expect("a record")),
            Setting::Unset => None,
        };
        let envelope = parts.wraps.as_slice().first();
        let envelope = envelope.map(|wrap| wrap.envelope.clone());
        Storage::holds(ask, password, envelope, list, packs)
    }

    fn holds(
        ask: LinkCreate,
        password: Option<Record>,
        envelope: Option<Envelope>,
        list: Vec<u8>,
        packs: Packs,
    ) -> Storage {
        let options = ask.options;
        Storage {
            face: LinkFace {
                kind: ask.kind,
                title: options.title.clone(),
                message: options.message.clone(),
                password: if password.is_some() {
                    Switch::On
                } else {
                    Switch::Off
                },
                app_only: options.app_only,
                open_log: options.open_log,
            },
            open: OpenLink {
                link: ask.link,
                space: ask.space,
                kind: ask.kind,
                manifest: ask.manifest,
                credential: credential(1),
                until: NOON,
                rights: options.rights,
                watermark: options.watermark,
                title: options.title,
                message: options.message,
                key: envelope.map_or(Setting::Unset, Setting::Is),
                request: ask.request,
                comments: ask.comments,
            },
            password,
            proven: false,
            credentials: 0,
            list,
            packs,
            counts_devices: false,
            knows_link: true,
            says: VecDeque::new(),
            login_says: VecDeque::new(),
            verbs: Vec::new(),
            steps: Vec::new(),
            over: Vec::new(),
        }
    }

    /// The link, of the service `base`.
    #[must_use]
    pub fn link(base: &str) -> LinkUrl {
        LinkUrl::new(base, id(), KEY).expect("a link")
    }

    /// The link takes files from now on: `to` is sealed as whoever makes a link does it.
    pub fn takes_files(&mut self, to: &SendTo, entropy: &mut dyn Entropy) {
        self.open.request = Setting::Is(to.seal(&KEY, entropy).expect("a sealed key"));
    }

    /// Answers a question of which it has only the bytes.
    pub fn answer(&mut self, question: &Question) -> Vec<u8> {
        self.answer_over(&question.over, &question.to_bytes().expect("a question"))
    }

    /// Answers the bytes that came over `connection`.
    pub fn answer_on(&mut self, connection: &mut Connection, bytes: &[u8]) -> Vec<u8> {
        let Some(over) = connection.over.clone() else {
            return self.hello(connection, bytes);
        };
        self.answer_over(&over, bytes)
    }

    fn hello(&mut self, connection: &mut Connection, bytes: &[u8]) -> Vec<u8> {
        let asked = RequestFrame::split(bytes).expect("a whole question");
        let Ok(Any::Hello(hello)) = Any::decode(asked.prefix.verb, asked.header) else {
            panic!("the first question is {:?}", asked.prefix.verb)
        };
        let over = match hello.caller {
            Caller::Stranger => {
                self.proven = false;
                Over::Nobody
            }
            Caller::Known => {
                let body = HelloBody::decode(asked.body).expect("the body of a hello");
                Over::Link(body.credential)
            }
        };
        if over != Over::Nobody && over != Over::Link(credential(self.credentials)) {
            return too_old();
        }
        connection.over = Some(over);
        let map = MapMark::new(MapEpoch::FIRST, MapHash::from_bytes([1; 48])).expect("a map");
        let answer = HelloAnswer {
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map,
            load: Load::Free,
            smallest: ClientVersion::new(0, 0, 1),
            stand: Setting::Unset,
        };
        done(answer, &[])
    }

    fn answer_over(&mut self, over: &Over, bytes: &[u8]) -> Vec<u8> {
        let asked = RequestFrame::split(bytes).expect("a whole question");
        self.verbs.push(asked.prefix.verb);
        self.over.push(over.clone());
        match Any::decode(asked.prefix.verb, asked.header).expect("a question") {
            Any::LinkResolve(asked) => self.resolve(&asked, over),
            Any::LinkLogin(step) => self.login(&step, asked.body),
            Any::ObjectGet(_) if *over != Over::Link(credential(self.credentials)) => too_old(),
            Any::ObjectGet(wanted) => self.object(&wanted),
            other => panic!("a visitor asks {:?}", other.verb()),
        }
    }

    fn resolve(&mut self, asked: &LinkResolve, over: &Over) -> Vec<u8> {
        let link = self.open.link;
        assert_eq!(asked.asked, AskedLink::Id { link });
        self.steps.push(asked.step);
        if !self.knows_link {
            let what = Missing::Link;
            return refused(NotFound { what }.into());
        }
        let plain = |outcome| done(LinkResolveAnswer { outcome }, &[]);
        if let Some(outcome) = self.says.pop_front() {
            return plain(outcome);
        }
        let needs_device = self.counts_devices && asked.device == Setting::Unset;
        match asked.step {
            LinkStep::Look => done(
                LinkResolveAnswer {
                    outcome: LinkOpened::Face,
                },
                &self.face.encode().expect("a face"),
            ),
            LinkStep::Open | LinkStep::OpenAndBeNamed
                if self.password.is_some() && !self.proven =>
            {
                plain(LinkOpened::Password)
            }
            LinkStep::Open | LinkStep::OpenAndBeNamed if needs_device => {
                plain(LinkOpened::WhichDevice)
            }
            LinkStep::GoOn if *over != Over::Link(credential(self.credentials)) => {
                plain(LinkOpened::OldCredential)
            }
            LinkStep::Open | LinkStep::OpenAndBeNamed | LinkStep::GoOn => {
                self.credentials += 1;
                self.open.credential = credential(self.credentials);
                done(
                    LinkResolveAnswer {
                        outcome: LinkOpened::Open,
                    },
                    &self.open.encode().expect("an open link"),
                )
            }
        }
    }

    fn login(&mut self, asked: &LinkLogin, body: &[u8]) -> Vec<u8> {
        let plain = |outcome| done(LinkLoginAnswer { outcome }, &[]);
        if let Some(outcome) = self.login_says.pop_front() {
            return plain(outcome);
        }
        let Some(record) = &self.password else {
            return plain(LoginOutcome::NoPassword);
        };
        match asked.step {
            LoginStep::First => {
                let login = LoginId::from_bytes([1; 16]);
                done(
                    LinkLoginAnswer {
                        outcome: LoginOutcome::GoOn { login },
                    },
                    &record.challenge().to_bytes(),
                )
            }
            LoginStep::Second { .. } => {
                self.proven = record.verify(body.try_into().expect("a proof has 32 bytes"));
                plain(if self.proven {
                    LoginOutcome::Right
                } else {
                    LoginOutcome::Wrong {
                        left: GuessesLeft::new(4).expect("four tries"),
                    }
                })
            }
        }
    }

    fn object(&self, asked: &ObjectGet) -> Vec<u8> {
        assert_eq!(asked.space, SPACE);
        let Wanted::Pack { id } = &asked.object else {
            panic!("{:?}", asked.object)
        };
        let whole = match self.packs.get(id) {
            Some(pack) => pack,
            None => &self.list,
        };
        let from = asked.from.get() as usize;
        let end = match asked.much {
            HowMuch::ToTheEnd => whole.len(),
            HowMuch::Bytes { count } => from + count.get() as usize,
        };
        let answer = ObjectGetAnswer {
            whole: ReadLength::new(whole.len() as u64).expect("a pack has bytes"),
            hash: pack_name(whole),
            length: ReadBytes::new((end - from) as u64).expect("a part of a pack"),
        };
        done(answer, &whole[from..end])
    }

    /// Goes on until the person has to do something.
    pub fn drive(&mut self, visit: &mut Visit) {
        for _ in 0..50 {
            match visit.next() {
                Next::Ask(question) => {
                    let answer = self.answer(&question);
                    visit.heard(Heard::read(&question.asks, &answer));
                }
                Next::Work => visit.work(&Policy::strongest()),
                Next::Device => visit.device(DEVICE),
                Next::Unwrap(_) | Next::Show(_) => return,
            }
        }
        panic!("the visit does not come to an end: {:?}", self.verbs);
    }

    /// Every connection was closed. A password that was right counts for one connection only.
    pub fn new_connection(&mut self) {
        self.proven = false;
    }
}
