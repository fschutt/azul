//! Helpers the tests share: a seeded generator (SplitMix64, no dependency), hex, the fixture keys and
//! anchors (`fixture_anchors`, `issue_fixture`), the placement of the fixture's account (`FixedGroups`,
//! `placement`: the test double of `AccountGroups`, which exists in test support only), what the
//! fixture's device and app say in `hello` (`shown`, `shown_app`, `shown_nothing`), how the fixture's
//! device shows an assertion (`held`), manual signing of hand-made structures (the issuer refuses what the verifier refuses, so the tests that need those sign
//! them themselves), and the crafting of raw credentials around an arbitrary payload value.
#![allow(dead_code)]

use std::sync::OnceLock;

use azlin_cbor::{encode, IntMapBuilder, Limits, Map, Value};
use azlin_creds::{
    sign_shown, AccountGroups, Assertion, Canonical, CertBody, Certificate, Credential,
    CredentialClaims, CredentialIssuer, End, GrantClaims, Holder, HolderProof, NodeTime, Scopes,
    SeedSigner, Shown, ShownPaper, ShownTo, SignError, SignOrder, Signer, VerifierNow, VerifyRules,
    CREDENTIAL_CERT_V1, CREDENTIAL_V3, SHOWN_V1,
};
use azlin_keys::{Entropy, EntropyError, Span};
use azlin_regbase::{
    document_verifier, new_key_suite, sign_hello_proof, signing_input, AccountId, AnchorSet,
    AnchorsFrom, CredentialNonce, DeviceId, DocumentKey, Domain, Exporter, FamilyId, HardwareChip,
    HardwareKey, HardwareKind, HelloFrom, HelloProof, KeyEpoch, KeyWindow, LeaderTime, MapEpoch,
    MapHash, MapMark, MemberId, MetaGroupId, Place, PolicyEpoch, SignatureSet, SignerPublic,
};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

/// SplitMix64: the seeded generator of every property test. A failing case prints its seed, and
/// `SplitMix64::new(seed)` replays it.
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        SplitMix64(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (`n > 0`); the modulo bias is irrelevant for tests.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    pub fn id16(&mut self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for chunk in out.chunks_mut(8) {
            let word = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        out
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd hex length: {text}");
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex digit"))
        .collect()
}

pub fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

pub fn node(secs: u64) -> NodeTime {
    NodeTime::from_secs(secs)
}

/// A trusted node clock reading `secs`.
pub fn now(secs: u64) -> VerifierNow {
    VerifierNow::trusted(node(secs))
}

/// The random bytes of the tests: the same ones for the same seed, so that a signature, and with it a
/// golden vector, is the same on every machine.
pub struct Drawn(SplitMix64);

impl Drawn {
    pub fn new(seed: u64) -> Drawn {
        Drawn(SplitMix64::new(seed))
    }
}

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in out.chunks_mut(8) {
            let word = self.0.next_u64().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        Ok(())
    }
}

/// A fresh source of random bytes, always the same one.
pub fn ent() -> Drawn {
    Drawn::new(0x0E47)
}

/// The secret of key `n`: the suite of new keys, then 64 times the byte `n` (one seed of 32 bytes for
/// each of the two algorithms).
pub fn secret_of(n: u8) -> Vec<u8> {
    [new_key_suite().0.to_be_bytes().as_slice(), &[n; 64]].concat()
}

pub fn document_key(n: u8) -> DocumentKey {
    DocumentKey::from_secret(&secret_of(n)).expect("64 bytes are the seeds of a key")
}

/// Key `n` twice: as the `SeedSigner` the issuers get, which signs typed documents only, and as the
/// bare key, with which a test signs bytes no issuer would sign.
pub struct TestKey {
    signer: SeedSigner,
    key: DocumentKey,
}

impl TestKey {
    /// The signature set of any bytes under any domain.
    pub fn over(&self, domain: &Domain, bytes: &[u8]) -> SignatureSet {
        self.key
            .sign(domain, bytes, &mut ent())
            .expect("a signature")
    }
}

impl Signer for TestKey {
    fn public(&self) -> SignerPublic {
        self.signer.public()
    }

    fn sign(&self, order: &SignOrder, ent: &mut dyn Entropy) -> Result<SignatureSet, SignError> {
        self.signer.sign(order, ent)
    }
}

pub fn signer(n: u8) -> TestKey {
    TestKey {
        signer: SeedSigner::new(document_key(n)),
        key: document_key(n),
    }
}

/// Whether `sig` is a signature set of `public` over `bytes` under `domain`, asked of the verifier and
/// not of this crate's own checks.
pub fn holds(domain: &Domain, bytes: &[u8], public: &SignerPublic, sig: &SignatureSet) -> bool {
    public
        .check(&document_verifier(), &signing_input(domain, bytes), sig)
        .is_ok()
}

/// The set with one bit of its classical signature changed. It is still a complete set.
pub fn spoiled(sig: &SignatureSet) -> SignatureSet {
    with_flipped(sig, 60)
}

/// The set with the lowest bit of byte `at` changed. Bytes 50 to 113 are the Ed25519 signature, the
/// bytes from 138 on the ML-DSA one; in between and before them are the header and the two heads.
pub fn with_flipped(sig: &SignatureSet, at: usize) -> SignatureSet {
    let mut bytes = sig.as_bytes().to_vec();
    bytes[at] ^= 0x01;
    SignatureSet::from_bytes(&bytes).expect("a changed signature is still a complete set")
}

/// The bytes of a set that holds only one of the two signatures: 0 is the Ed25519 one, 1 the ML-DSA
/// one. Apart from the missing record it is well formed: the count says 1, the header names the key of
/// the record that is left.
pub fn half_of(sig: &SignatureSet, left: usize) -> Vec<u8> {
    let bytes = sig.as_bytes();
    let record = if left == 0 {
        &bytes[26..114]
    } else {
        &bytes[114..]
    };
    let mut half = bytes[..24].to_vec();
    half[7..23].copy_from_slice(&record[4..20]);
    half.extend_from_slice(&1u16.to_be_bytes());
    half.extend_from_slice(record);
    half
}

pub const GROUP: MetaGroupId = MetaGroupId::new(1);
pub const EPOCH: KeyEpoch = KeyEpoch::new(7);

/// The moment the fixture's credentials are issued, and their lifetime.
pub const ISSUED: u64 = 100_000;
pub const LIFETIME: u64 = 3_600;
/// The window of the fixture's certificate: it covers the whole of a day around `ISSUED`.
pub const CERT_FROM: u64 = 50_000;
pub const CERT_SPAN: u64 = 30 * 86_400;

/// The account, the member and the device of `grant()`, and the app of `app_claims`.
pub const ACCOUNT: AccountId = AccountId::from_bytes([0x11; 16]);
pub const MEMBER: MemberId = MemberId::from_bytes([0x22; 16]);
pub const DEVICE: DeviceId = DeviceId::from_bytes([0x33; 16]);

/// The value that belongs to one connection: every credential of the tests is shown on this one.
pub static EXPORTER: Exporter = Exporter::from_bytes([0xE7; 64]);

/// The key of the fixture's device.
pub fn device_key() -> &'static DocumentKey {
    static KEY: OnceLock<DocumentKey> = OnceLock::new();
    KEY.get_or_init(|| document_key(31))
}

/// The key of the fixture's app principal.
pub fn app_key() -> &'static DocumentKey {
    static KEY: OnceLock<DocumentKey> = OnceLock::new();
    KEY.get_or_init(|| document_key(32))
}

/// What `key` says in `hello` on the connection with `exporter`.
pub fn hello(from: &HelloFrom, exporter: &Exporter, key: &DocumentKey) -> HelloProof {
    sign_hello_proof(from, &ACCOUNT, exporter, key, &mut ent()).expect("a proof")
}

/// The fixture's device shows its credential: its key and its signature over the connection.
pub fn shown() -> Shown<'static> {
    static PROOF: OnceLock<HelloProof> = OnceLock::new();
    Shown {
        exporter: &EXPORTER,
        proof: Some(
            PROOF.get_or_init(|| hello(&HelloFrom::Device(DEVICE), &EXPORTER, device_key())),
        ),
    }
}

/// The fixture's app principal shows its credential.
pub fn shown_app() -> Shown<'static> {
    static PROOF: OnceLock<HelloProof> = OnceLock::new();
    Shown {
        exporter: &EXPORTER,
        proof: Some(PROOF.get_or_init(|| hello(&HelloFrom::App(MEMBER), &EXPORTER, app_key()))),
    }
}

/// Whoever follows a link shows its credential: no key, no signature.
pub fn shown_nothing() -> Shown<'static> {
    Shown {
        exporter: &EXPORTER,
        proof: None,
    }
}

/// The place in the team log that the papers of the fixture name: entry 58, after two restores.
pub fn place() -> Place {
    Place {
        seq: ChainSeq::new(58),
        hash: Hash48::from_bytes([0xB7; 48]),
        restores: RestoreEpoch::new(2),
    }
}

/// Another place: the next entry.
pub fn next_place() -> Place {
    Place {
        seq: ChainSeq::new(59),
        hash: Hash48::from_bytes([0xB8; 48]),
        restores: RestoreEpoch::new(2),
    }
}

/// Anchors from the map with this number.
pub fn from_map(number: u64) -> AnchorsFrom {
    let mark = MapMark::new(
        MapEpoch::new(number).expect("a map has a number from 1 on"),
        MapHash::of(&format!("map {number}")),
    );
    AnchorsFrom::Map(mark.expect("the mark of a map"))
}

/// To whom the assertions of the tests are shown: us, who took the connection with [`EXPORTER`]. The holder
/// opened it.
pub fn to_us() -> ShownTo {
    ShownTo::Connection {
        exporter: EXPORTER,
        by: End::Caller,
    }
}

/// An assertion as somebody shows it, with what the receiver sees himself.
pub struct Held {
    pub to: ShownTo,
    pub proof: HolderProof,
}

impl Held {
    pub fn paper(&self) -> ShownPaper<'_> {
        ShownPaper {
            to: &self.to,
            proof: &self.proof,
        }
    }
}

/// `paper` as the holder of `key` shows it to `to`.
pub fn held_by(paper: &Assertion, to: ShownTo, key: &DocumentKey) -> Held {
    let proof = sign_shown(paper, &to, key, &mut ent()).expect("a proof");
    Held { to, proof }
}

/// `paper` as the fixture's device shows it to us.
pub fn held(paper: &Assertion) -> Held {
    held_by(paper, to_us(), device_key())
}

/// The same for the bytes of an assertion. Bytes that are no assertion are refused before anybody looks
/// at the proof, so a signature of the right key over an empty text stands beside them.
pub fn held_bytes(bytes: &[u8]) -> Held {
    match Assertion::decode(bytes) {
        Ok(paper) => held(&paper),
        Err(_) => Held {
            to: to_us(),
            proof: HolderProof {
                public: device_key().public().clone(),
                signatures: device_key()
                    .sign(&SHOWN_V1, b"", &mut ent())
                    .expect("a signature"),
            },
        },
    }
}

/// A hardware key whose public half is a real point of the curve (the generator of P-256), so that the
/// type takes it. The tests of this crate never sign with it; that a chip's signature is accepted is
/// tested in azlin-regbase, where the check stands.
pub fn chip_key(chip: HardwareChip) -> HardwareKey {
    let point = from_hex(
        "046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296\
         4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
    );
    HardwareKey::new(HardwareKind::P256, chip, &point).expect("a point of the curve")
}

/// The keys, the anchors and the certificate of one metadata group.
pub struct Fixture {
    pub identity: TestKey,
    pub cred: TestKey,
    pub anchors: AnchorSet,
    pub cert: Certificate,
    pub rules: VerifyRules,
}

/// The anchors of one group: the identity key of seed `identity_seed`, with these windows (a window
/// `(from, until)`, `until = None` for one that never ends).
pub fn fixture_anchors(
    group: MetaGroupId,
    identity_seed: u8,
    windows: &[(u64, Option<u64>)],
) -> AnchorSet {
    let identity = signer(identity_seed);
    AnchorSet {
        payments: Vec::new(),
        operator: Vec::new(),
        identity: windows
            .iter()
            .map(|(from, until)| {
                (
                    group,
                    KeyWindow {
                        public: identity.public(),
                        not_before: at(*from),
                        not_after: until.map(at),
                        revoked_from: None,
                    },
                )
            })
            .collect(),
        from: from_map(1),
    }
}

/// A group with identity seed 1 (open-ended window from 0) and credential seed 2, certified for
/// `[CERT_FROM, CERT_FROM + CERT_SPAN)` at epoch `EPOCH`.
pub fn fixture() -> Fixture {
    let identity = signer(1);
    let cred = signer(2);
    let anchors = fixture_anchors(GROUP, 1, &[(0, None)]);
    let cert = azlin_creds::certify(
        &identity,
        GROUP,
        EPOCH,
        cred.public(),
        at(CERT_FROM),
        at(CERT_FROM + CERT_SPAN),
        &mut ent(),
    )
    .expect("the fixture's certificate");
    Fixture {
        identity,
        cred,
        anchors,
        cert,
        rules: VerifyRules::default(),
    }
}

/// A placement table of fixed rows: the test double of `AccountGroups` (decision D-W1S9E3: the crate has
/// no implementation that answers for every account; this one lives in test support). An account that
/// is not in the table is unknown (`None`).
pub struct FixedGroups(pub Vec<(AccountId, MetaGroupId)>);

impl FixedGroups {
    /// The table of these rows.
    pub fn of(rows: &[(AccountId, MetaGroupId)]) -> FixedGroups {
        FixedGroups(rows.to_vec())
    }
}

impl AccountGroups for FixedGroups {
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId> {
        self.0
            .iter()
            .find(|(known, _)| known == account)
            .map(|(_, group)| *group)
    }
}

/// The placement of the fixture: the account of `grant()` lives on `GROUP`, the group of `fixture()`.
pub fn placement() -> FixedGroups {
    FixedGroups::of(&[(grant().account, GROUP)])
}

/// The claims of a device credential: a device, its family and its key, no scopes.
pub fn grant() -> GrantClaims {
    GrantClaims {
        account: ACCOUNT,
        member: MEMBER,
        device: Some(DEVICE),
        family: Some(FamilyId::from_bytes([0x44; 16])),
        policy_epoch: PolicyEpoch::new(3),
        scopes: None,
        issued_at: at(ISSUED),
        expires_at: at(ISSUED + LIFETIME),
        nonce: CredentialNonce::from_bytes([0x55; 16]),
        sso: None,
        holder: Holder::Key(device_key().public().id()),
        hardware: None,
        place: place(),
    }
}

/// The same claims for an app principal: no device, no family, the app's key, these scopes.
pub fn as_app(mut c: CredentialClaims, scopes: Scopes) -> CredentialClaims {
    c.device = None;
    c.family = None;
    c.scopes = Some(scopes);
    c.holder = Holder::Key(app_key().public().id());
    c
}

/// The same claims for a link or a request: no device, no family and no key, these scopes.
pub fn as_link(mut c: CredentialClaims, scopes: Option<Scopes>) -> CredentialClaims {
    c.device = None;
    c.family = None;
    c.scopes = scopes;
    c.holder = Holder::WhoeverHasIt;
    c
}

/// A credential through the real issuer (the probe and `issue`).
pub fn issue_fixture() -> (Fixture, Credential) {
    let f = fixture();
    let credential = {
        let issuer =
            CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
                .expect("the fixture's issuer");
        issuer
            .issue(grant(), &mut ent())
            .expect("the fixture's credential")
    };
    (f, credential)
}

/// The claims of a grant with the fixture's key epoch.
pub fn claims_of(g: GrantClaims) -> CredentialClaims {
    CredentialClaims {
        account: g.account,
        member: g.member,
        device: g.device,
        family: g.family,
        policy_epoch: g.policy_epoch,
        scopes: g.scopes,
        issued_at: g.issued_at,
        expires_at: g.expires_at,
        key_epoch: EPOCH,
        nonce: g.nonce,
        sso: g.sso,
        holder: g.holder,
        hardware: g.hardware,
        place: g.place,
    }
}

/// A credential of arbitrary claims, signed by `cred` and carrying `cert`: what the issuer refuses to
/// make and the verifier must refuse.
pub fn signed_credential(
    cred: &TestKey,
    cert: &Certificate,
    claims: CredentialClaims,
) -> Credential {
    let payload = claims.canonical_bytes().expect("canonical claims");
    let sig = cred.over(&CREDENTIAL_V3, &payload);
    Credential::from_parts(claims, cert.clone(), sig).expect("a credential")
}

/// A certificate of arbitrary fields signed by `identity` over its body (`certify` refuses a window
/// that is not sane; a verifier must too).
pub fn signed_cert(
    identity: &TestKey,
    group: MetaGroupId,
    epoch: KeyEpoch,
    cred_pub: SignerPublic,
    not_before: u64,
    not_after: u64,
) -> Certificate {
    let body = CertBody {
        group,
        epoch,
        cred_pub: &cred_pub,
        identity: identity.public().id(),
        not_before: at(not_before),
        not_after: at(not_after),
    };
    let bytes = body.canonical_bytes().expect("the body");
    Certificate {
        group,
        epoch,
        identity: body.identity,
        not_before: body.not_before,
        not_after: body.not_after,
        identity_sig: identity.over(&CREDENTIAL_CERT_V1, &bytes),
        cred_pub,
    }
}

/// The limits big enough for any hand-made structure of the tests.
pub const BIG: Limits = Limits {
    max_input: 1 << 20,
    max_depth: 8,
    max_items: 65_536,
    max_total_items: 1 << 20,
    max_text: 1 << 20,
};

/// The bytes of a credential around an arbitrary payload VALUE (a map the test built by hand): the
/// payload is signed by `cred`, the certificate is `cert`.
pub fn craft_credential(cred: &TestKey, cert: &Certificate, payload: &Value) -> Vec<u8> {
    let payload_bytes = encode(payload, &BIG).expect("the payload");
    let sig = cred.over(&CREDENTIAL_V3, &payload_bytes);
    let cert = cert.to_value().expect("the certificate");
    wrapped(&payload_bytes, cert, sig.as_bytes())
}

/// The wrapper of a signed document: the payload, what names or certifies its key, the bytes of the
/// signature set. A credential, an assertion and an entitlement all have this form.
pub fn wrapped(payload: &[u8], key: Value, sig: &[u8]) -> Vec<u8> {
    let outer = IntMapBuilder::new()
        .put(1, Value::Bytes(payload.to_vec()))
        .put(2, key)
        .put(3, Value::Bytes(sig.to_vec()))
        .build()
        .expect("the wrapper");
    encode(&outer, &BIG).expect("the document")
}

/// The map `value` with another value under `key`.
pub fn with_key(value: &Value, key: u64, new: Value) -> Value {
    let Value::Map(map) = value else {
        panic!("not a map");
    };
    let mut entries: Vec<(Value, Value)> = map.iter().cloned().collect();
    entries.retain(|(k, _)| *k != Value::Uint(key));
    entries.push((Value::Uint(key), new));
    Value::Map(Map::from_entries(entries).expect("a map"))
}

/// The holder of a credential as the crate writes it: 1 is the holder of a key, with the key's id, 2 is
/// whoever has the credential.
pub fn holder_value(holder: &Holder) -> Value {
    let b = match holder {
        Holder::Key(id) => IntMapBuilder::new()
            .put(1, Value::Uint(1))
            .put(2, Value::Bytes(id.as_bytes().to_vec())),
        Holder::WhoeverHasIt => IntMapBuilder::new().put(1, Value::Uint(2)),
    };
    b.build().expect("a holder")
}

/// A hardware key as the crate writes it: the kind, the chip, the public key.
pub fn hardware_value(kind: u64, chip: u64, public: &[u8]) -> Value {
    IntMapBuilder::new()
        .put(1, Value::Uint(kind))
        .put(2, Value::Uint(chip))
        .put(3, Value::Bytes(public.to_vec()))
        .build()
        .expect("a hardware key")
}

/// The payload map of a credential's claims, key by key as the crate writes it (the keys are part of
/// the wire form; the vectors pin them).
pub fn payload_map(c: &CredentialClaims) -> IntMapBuilder {
    payload_map_without_holder(c)
        .put(13, holder_value(&c.holder))
        .crit(&[13])
}

/// The same without the claim that says who may use the credential.
pub fn payload_map_without_holder(c: &CredentialClaims) -> IntMapBuilder {
    let mut b = IntMapBuilder::new()
        .put(1, Value::Bytes(c.account.as_bytes().to_vec()))
        .put(2, Value::Bytes(c.member.as_bytes().to_vec()));
    if let Some(device) = &c.device {
        b = b.put(3, Value::Bytes(device.as_bytes().to_vec()));
    }
    if let Some(family) = &c.family {
        b = b.put(4, Value::Bytes(family.as_bytes().to_vec()));
    }
    b.put(5, Value::Uint(u64::from(c.policy_epoch.get())))
        .put(7, Value::Uint(c.issued_at.as_secs()))
        .put(8, Value::Uint(c.expires_at.as_secs()))
        .put(9, Value::Uint(u64::from(c.key_epoch.get())))
        .put(10, Value::Bytes(c.nonce.as_bytes().to_vec()))
        .put(14, place_value(&c.place))
}

/// A place in the team log as a paper writes it: the number of the entry, its hash, the number of the
/// newest restore.
pub fn place_value(place: &Place) -> Value {
    IntMapBuilder::new()
        .put(1, Value::Uint(place.seq.get()))
        .put(2, Value::Bytes(place.hash.as_bytes().to_vec()))
        .put(3, Value::Uint(place.restores.get()))
        .build()
        .expect("a place")
}

/// A span of `secs` seconds.
pub fn span(secs: u64) -> Span {
    Span::secs(secs)
}
