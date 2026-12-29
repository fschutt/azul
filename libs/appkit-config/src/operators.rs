//! The storage operators a person may add beside Azlin: their signed cards, what is pinned of them, and the rules a
//! new card is judged by. Pure: no file, no keyring, no network (azlin-cloud-kit's `operators` has those).
//!
//! **A card** is a text file of at most [`MAX_CARD_BYTES`]:
//!
//! ```json
//! { "format": "azlin.operator-card", "version": 1, "suite": 3,
//!   "body": "<base64 of the JSON below>",
//!   "keys": "<base64 of the operator's public keys>",
//!   "signature": "<base64 of the signature set over the bytes of body>" }
//!
//! { "name": "Nordlicht Storage", "token_server": "https://token.nordlicht.example",
//!   "hosts": [".s3.nordlicht.example"], "contact": "support@nordlicht.example", "serial": 3,
//!   "price_keys": [ { "generation": 1, "suite": 3, "key": "<base64>" } ] }
//! ```
//!
//! The body is signed as the bytes it was written as, in the domain [`CARD_DOMAIN`], under suite 3 (Ed25519 and
//! ML-DSA-87, both required). The operator's id is the hash of its suite and its public keys, so a card with another
//! key is another operator, whatever name it carries.
//!
//! **What a drive token is bound to** is that id. A process that may write the files of the user can swap `drives.json`,
//! the shared config and the stored cards; it cannot make a card of the same id with another address.
//!
//! **A link** is short enough for a QR code: `azlin-operator:token.nordlicht.example#<id>`. It names where the card is
//! fetched (`GET /v1/operator`) and which id it must have, so the server that answers cannot be another one.
//!
//! **Azlin is built in** ([`crate::anchors::TOKEN_SERVER`]). A card names neither an Azlin host nor anything that reads
//! like Azlin, and no operator takes the place of another by its name ([`judge`]).

use std::fmt;

use azul_crypto::{
    hash::sha384_parts,
    registry::SUITE_STRONG_1024,
    rng::Rng,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, SuiteId,
};
use azul_storage::{
    operator::{OperatorTrust, PriceKey, MAX_PRICE_KEYS, OPERATOR_ID_HEX},
    trust::host_of_url,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization as _};

/// The `format` of a card.
pub const CARD_FORMAT: &str = "azlin.operator-card";
/// The newest `version` this build reads.
pub const CARD_VERSION: u32 = 1;
/// The domain of a card's signature.
pub const CARD_DOMAIN: &str = "azlin-operator-card-v1";
/// The longest card.
pub const MAX_CARD_BYTES: usize = 32 * 1024;
/// The longest body in it, before base64: three price keys of 3,500 characters and the other words.
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// What a card's short form starts with.
pub const LINK_PREFIX: &str = "azlin-operator:";
/// The path a token server answers its operator's card at.
pub const CARD_PATH: &str = "/v1/operator";
/// How many operators a person may add.
pub const MAX_OPERATORS: usize = 8;
/// The longest name, in characters.
pub const MAX_NAME_CHARS: usize = 40;
/// The longest name in the pins' text, in bytes (a name in CJK characters has three for each).
pub const MAX_NAME_BYTES: usize = 120;
/// The longest contact line, in bytes.
pub const MAX_CONTACT_BYTES: usize = 200;
/// The highest serial: what every JSON reader keeps exact.
pub const MAX_SERIAL: u64 = (1 << 53) - 1;
/// The hex digits of [`Operator::mark`]: short, because eight pins share one keyring entry.
const MARK_HEX: usize = 16;
/// The name of the test cluster's card.
pub const TEST_CLUSTER: &str = "Test cluster";

/// Why a card is not taken. `Display` is an English sentence; the apps word each kind themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardError {
    /// The text is no card (damaged, cut off, something else).
    NotACard(String),
    /// A newer format than this build reads.
    TooNew,
    /// The signature is not the operator's, or a byte was changed.
    BadSignature,
    /// The card is signed and says something no card may say (an Azlin host, an address in the clear).
    Refused(String),
    /// Its name reads like Azlin's own.
    ReadsLikeAzlin(String),
    /// Another operator on this computer has this name, or one that reads the same.
    NameTaken { name: String, theirs: String },
    /// An older card than the one on this computer.
    Older { have: u64, offered: u64 },
    /// Another card under the number of the one on this computer: the operator counts up with every card.
    SameNumber(u64),
    /// The link names another operator than the card that came.
    AnotherOperator { wanted: String, got: String },
    /// No room for one more.
    Full,
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CardError::NotACard(why) => write!(f, "this is no operator card: {why}"),
            CardError::TooNew => f.write_str("this card needs a newer version of the program"),
            CardError::BadSignature => {
                f.write_str("the signature on this card is wrong: it was changed, or it is not from this operator")
            }
            CardError::Refused(why) => write!(f, "this card is refused: {why}"),
            CardError::ReadsLikeAzlin(name) => {
                write!(f, "the name \"{name}\" reads like Azlin, and this card is not Azlin's")
            }
            CardError::NameTaken { name, theirs } => write!(
                f,
                "\"{name}\" reads like the operator {theirs}, which is on this computer with another key"
            ),
            CardError::Older { have, offered } => {
                write!(f, "this card is older (number {offered}) than the one on this computer (number {have})")
            }
            CardError::SameNumber(number) => write!(
                f,
                "this card has the number of the one on this computer ({number}) and says something else: the operator has to give a new card a new number"
            ),
            CardError::AnotherOperator { wanted, got } => {
                write!(f, "the link names the operator {wanted}, and the server answered with the card of {got}")
            }
            CardError::Full => write!(f, "there is room for {MAX_OPERATORS} operators"),
        }
    }
}

impl std::error::Error for CardError {}

/// A price key as a card spells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceKeyText {
    pub generation: u32,
    /// The suite it signs under: 3, Ed25519 and ML-DSA-87. A key of a suite this build does not know is passed over, not an
    /// error.
    pub suite: u16,
    /// The public key, base64.
    pub key: String,
}

/// What an operator writes on its card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardBody {
    pub name: String,
    pub token_server: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub contact: String,
    /// Counts up with every new card of the operator.
    pub serial: u64,
    /// The test cluster of this computer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub price_keys: Vec<PriceKeyText>,
}

/// The card's outer text.
#[derive(Serialize, Deserialize)]
struct CardText {
    format: String,
    version: u32,
    suite: u16,
    body: String,
    keys: String,
    signature: String,
}

/// An operator whose card was read and whose signature is right. Made by [`Operator::read`] and by nothing else.
#[derive(Clone, PartialEq, Eq)]
pub struct Operator {
    trust: OperatorTrust,
    contact: String,
    serial: u64,
    mark: String,
    text: String,
}

impl fmt::Debug for Operator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operator")
            .field("trust", &self.trust)
            .field("serial", &self.serial)
            .finish_non_exhaustive()
    }
}

/// The id of the operator whose public keys under `suite` are `keys`.
fn id_of(suite: SuiteId, keys: &[u8]) -> String {
    let digest = sha384_parts(&[b"azlin-operator-id-v1", &suite.0.to_be_bytes(), keys]);
    digest
        .iter()
        .take(OPERATOR_ID_HEX / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `id` is an operator's id: 64 lower case hex digits.
#[must_use]
pub fn is_operator_id(id: &str) -> bool {
    id.len() == OPERATOR_ID_HEX
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The short form of an id a person compares: five groups of four digits, `3F7A-91C2-0B5D-77E0-A41C`.
#[must_use]
pub fn fingerprint(id: &str) -> String {
    let digits: Vec<char> = id
        .chars()
        .take(20)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    digits
        .chunks(4)
        .map(|group| group.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// The letters of `name` as an eye reads them: without case, accents, spaces and signs, look-alike letters of other
/// alphabets and digits as the Latin letter they look like. Two names with one skeleton pass for each other.
#[must_use]
pub fn skeleton(name: &str) -> String {
    let mut plain = String::new();
    for c in name
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
    {
        let read = match c {
            'а' | 'α' => 'a',
            'в' | 'β' | 'ß' => 'b',
            'с' | 'ϲ' => 'c',
            'ԁ' => 'd',
            'е' | 'ε' | 'є' | '3' => 'e',
            'ɡ' | '9' => 'g',
            'һ' | 'н' => 'h',
            // one stroke
            'і' | 'ι' | 'ı' | 'l' | '1' | 'ӏ' | 'ł' | '|' => 'i',
            'ј' => 'j',
            'к' | 'κ' => 'k',
            'м' | 'μ' => 'm',
            'п' | 'η' | 'ո' => 'n',
            'о' | 'ο' | 'σ' | '0' | 'ø' | 'օ' => 'o',
            'р' | 'ρ' => 'p',
            'ԛ' => 'q',
            'г' => 'r',
            'ѕ' | '5' => 's',
            'т' | 'τ' | '7' => 't',
            'υ' | 'ս' => 'u',
            'ν' | 'ѵ' => 'v',
            'ω' | 'ԝ' => 'w',
            'х' | 'χ' => 'x',
            'у' | 'γ' => 'y',
            'ζ' | '2' => 'z',
            other => other,
        };
        if read.is_alphanumeric() {
            plain.push(read);
        }
    }
    plain.replace("rn", "m").replace("vv", "w")
}

/// The alphabet of a letter: Latin, Greek and Cyrillic share shapes, and so do many of the rest (Cherokee, Lisu, the
/// phonetic letters), which are one group here. `None`: a Chinese, Japanese or Korean letter, which looks like none of
/// them and may stand beside each ("さくら Cloud").
fn alphabet(c: char) -> Option<u8> {
    // a to z with their accents, and the few Latin letters European names have besides
    let base = std::iter::once(c)
        .nfkd()
        .next()
        .map(|b| b.to_ascii_lowercase());
    let plain = matches!(u32::from(c), 0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x1E00..=0x1EFF);
    if (plain && base.is_some_and(|b| b.is_ascii_lowercase())) || "æœøłđðþßıÆŒØŁĐÐÞẞ".contains(c)
    {
        return Some(1);
    }
    match u32::from(c) {
        0x370..=0x3FF | 0x1F00..=0x1FFF => Some(2),
        0x400..=0x52F => Some(3),
        0x3041..=0x3096 | 0x30A1..=0x30FC | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7A3 => {
            None
        }
        _ => Some(4),
    }
}

/// A letter by its class that is a bare stroke (the click letters, a Chinese one), or shows nothing (the fillers of
/// Hangul), and a digit of another script.
fn no_letter_to_an_eye(c: char) -> bool {
    let stroke = matches!(
        u32::from(c),
        0x1C0..=0x1C3 | 0x115F | 0x1160 | 0x3164 | 0x4E28 | 0xFFA0
    );
    stroke || (c.is_numeric() && !c.is_ascii_digit())
}

/// Whether `name` may stand on a card: 2 to [`MAX_NAME_CHARS`] letters, digits, spaces and `. - & ' +`, at least two
/// letters, of one alphabet, and nothing that reads like Azlin.
fn check_name(name: &str) -> Result<(), CardError> {
    let refused = |why: &str| Err(CardError::Refused(format!("its name {why}")));
    let count = name.chars().count();
    if name.trim() != name || count < 2 || count > MAX_NAME_CHARS || name.len() > MAX_NAME_BYTES {
        return refused(&format!(
            "has 2 to {MAX_NAME_CHARS} characters, without a space around it"
        ));
    }
    if name.nfc().ne(name.chars())
        || !name
            .chars()
            .all(|c| (c.is_alphanumeric() && !no_letter_to_an_eye(c)) || " .-&'+".contains(c))
    {
        return refused("has a character no name needs");
    }
    if name.chars().filter(|c| c.is_alphabetic()).count() < 2 {
        return refused("has no letters");
    }
    let mut alphabets: Vec<u8> = name
        .chars()
        .filter(|c| c.is_alphabetic())
        .filter_map(alphabet)
        .collect();
    alphabets.sort_unstable();
    alphabets.dedup();
    if alphabets.len() > 1 {
        return refused("mixes letters of two alphabets that look the same");
    }
    if skeleton(name).contains(&skeleton("azlin")) {
        return Err(CardError::ReadsLikeAzlin(name.to_string()));
    }
    Ok(())
}

/// The policy a card is written and read under: our own ends, the strongest suites.
fn policy() -> Policy {
    Policy::strongest()
}

fn decode(what: &str, text: &str) -> Result<Vec<u8>, CardError> {
    STANDARD
        .decode(text.trim())
        .map_err(|_| CardError::NotACard(format!("its {what} is damaged")))
}

impl CardBody {
    /// The operator this body describes, for the keys whose id is `id`.
    fn checked(&self, id: &str) -> Result<(OperatorTrust, String), CardError> {
        check_name(&self.name)?;
        if self.serial == 0 || self.serial > MAX_SERIAL {
            return Err(CardError::Refused(String::from("its number is not from 1")));
        }
        let contact = self.contact.trim();
        if contact.len() > MAX_CONTACT_BYTES || contact.chars().any(char::is_control) {
            return Err(CardError::Refused(String::from(
                "its contact is no single line",
            )));
        }
        if self.price_keys.len() > MAX_PRICE_KEYS {
            return Err(CardError::Refused(format!(
                "it names more than {MAX_PRICE_KEYS} price keys"
            )));
        }
        let mut keys: Vec<PriceKey> = Vec::new();
        for key in self
            .price_keys
            .iter()
            .filter(|key| key.suite == SUITE_STRONG_1024.0)
        {
            let read = PriceKey::read(key.generation, &key.key).map_err(CardError::Refused)?;
            if keys.iter().any(|known| known.generation == key.generation) {
                return Err(CardError::Refused(format!(
                    "it names two price keys number {}",
                    key.generation
                )));
            }
            keys.push(read);
        }
        let trust = OperatorTrust::new(
            id,
            &self.name,
            &self.token_server,
            &self.hosts,
            self.test,
            keys,
        )
        .map_err(CardError::Refused)?;
        Ok((trust, contact.to_string()))
    }
}

/// Writes the card of `body`, signed with `keys` (suite 3).
///
/// # Errors
///
/// A body no reader takes (what [`Operator::read`] would say of it), or a random source that failed.
pub fn sign_card(
    keys: &SigningKeys,
    body: &CardBody,
    rng: &mut dyn Rng,
) -> Result<String, CardError> {
    let public = keys.verify_keys().to_bytes();
    body.checked(&id_of(keys.suite(), &public))?;
    let bytes = serde_json::to_vec(body).map_err(|e| CardError::NotACard(e.to_string()))?;
    let set = sig::sign(&policy(), keys, CARD_DOMAIN, &bytes, rng)
        .map_err(|e| CardError::NotACard(format!("it could not be signed ({e})")))?;
    let text = serde_json::to_string_pretty(&CardText {
        format: CARD_FORMAT.to_string(),
        version: CARD_VERSION,
        suite: keys.suite().0,
        body: STANDARD.encode(&bytes),
        keys: STANDARD.encode(&public),
        signature: STANDARD.encode(set.to_bytes()),
    })
    .map_err(|e| CardError::NotACard(e.to_string()))?;
    // What is handed out is what a reader takes.
    Operator::read(&text)?;
    Ok(text)
}

/// The card of the test cluster at `token_server` (`http://127.0.0.1:8081`): made on this computer when the person
/// presses "Use the test cluster", with a key that is thrown away. It names no price key, so its prices are shown as
/// what they are: not checked, and nothing to pay.
///
/// # Errors
///
/// An address that is not this computer, or a random source that failed.
pub fn test_cluster_card(token_server: &str, rng: &mut dyn Rng) -> Result<String, CardError> {
    let (_, keys) = sig::sig_keygen(SUITE_STRONG_1024, rng)
        .map_err(|e| CardError::NotACard(format!("no key was made ({e})")))?;
    let body = CardBody {
        name: TEST_CLUSTER.to_string(),
        token_server: token_server.trim().trim_end_matches('/').to_string(),
        hosts: Vec::new(),
        contact: String::new(),
        serial: 1,
        test: true,
        price_keys: Vec::new(),
    };
    sign_card(&keys, &body, rng)
}

impl Operator {
    /// Reads a card and checks its signature.
    ///
    /// # Errors
    ///
    /// [`CardError`]: no card, a signature that is not the operator's, a body no card may have.
    pub fn read(text: &str) -> Result<Operator, CardError> {
        let not = |why: &str| CardError::NotACard(why.to_string());
        if text.len() > MAX_CARD_BYTES {
            return Err(not("it is too long"));
        }
        let card: CardText =
            serde_json::from_str(text.trim()).map_err(|_| not("its text does not read"))?;
        if card.format != CARD_FORMAT {
            return Err(not("it is a file of another kind"));
        }
        if card.version > CARD_VERSION || SuiteId(card.suite) != SUITE_STRONG_1024 {
            return Err(CardError::TooNew);
        }
        let body = decode("text", &card.body)?;
        if body.len() > MAX_BODY_BYTES {
            return Err(not("it is too long"));
        }
        let public = decode("key", &card.keys)?;
        let suite = SuiteId(card.suite);
        let keys = VerifyKeys::from_bytes(suite, &public).map_err(|_| not("its key is damaged"))?;
        let policy = policy();
        let set = SigSet::from_bytes(&decode("signature", &card.signature)?, &policy.limits)
            .map_err(|_| not("its signature is damaged"))?;
        if set.suite != suite
            || !sig::verify(&policy, &keys, CARD_DOMAIN, &body, &set).is_verified()
        {
            return Err(CardError::BadSignature);
        }
        let mark = sha384_parts(&[b"azlin-operator-card-mark-v1", &body])
            .iter()
            .take(MARK_HEX / 2)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        // Signed: from here on it is the operator's own word, and still not taken unread.
        let body: CardBody =
            serde_json::from_slice(&body).map_err(|_| not("its fields do not read"))?;
        let (trust, contact) = body.checked(&id_of(suite, &public))?;
        Ok(Operator {
            trust,
            contact,
            serial: body.serial,
            mark,
            text: text.trim().to_string(),
        })
    }

    /// A short hash of what the card says: the same for the same words, whoever signed them again.
    #[must_use]
    pub fn mark(&self) -> &str {
        &self.mark
    }

    /// Where its drives' requests may go, for a transport.
    #[must_use]
    pub fn trust(&self) -> &OperatorTrust {
        &self.trust
    }

    /// Its id: 64 hex digits.
    #[must_use]
    pub fn id(&self) -> &str {
        self.trust.id()
    }

    /// The name on the card.
    #[must_use]
    pub fn name(&self) -> &str {
        self.trust.name()
    }

    /// The address of its token server.
    #[must_use]
    pub fn token_server(&self) -> &str {
        self.trust.token_server()
    }

    /// How to reach the operator; may be empty.
    #[must_use]
    pub fn contact(&self) -> &str {
        &self.contact
    }

    /// The number of the card.
    #[must_use]
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The test cluster of this computer.
    #[must_use]
    pub fn is_test(&self) -> bool {
        self.trust.is_test()
    }

    /// The five groups a person compares ([`fingerprint`]).
    #[must_use]
    pub fn fingerprint(&self) -> String {
        fingerprint(self.id())
    }

    /// The card as it was read.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The short form for a link or a QR code.
    #[must_use]
    pub fn link(&self) -> String {
        let server = self.token_server();
        let host = server.split_once("://").map_or(server, |(_, host)| host);
        format!("{LINK_PREFIX}{host}#{}", self.id())
    }
}

/// A card's short form: where it is fetched, and the id it must have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorLink {
    pub token_server: String,
    pub id: String,
}

impl OperatorLink {
    /// Reads `azlin-operator:<host[:port]>#<id>`. An address of this computer is reached over http, every other one over
    /// https.
    ///
    /// # Errors
    ///
    /// [`CardError::NotACard`] for a text that is no link, [`CardError::Refused`] for an address no card may name.
    pub fn read(text: &str) -> Result<OperatorLink, CardError> {
        let text = text.trim();
        let not = || {
            CardError::NotACard(format!(
                "a link reads {LINK_PREFIX}token.example.com#<64 digits>"
            ))
        };
        let rest = text.strip_prefix(LINK_PREFIX).ok_or_else(not)?;
        let (host, id) = rest.split_once('#').ok_or_else(not)?;
        if text.len() > 400 || !is_operator_id(id) {
            return Err(not());
        }
        let named = host_of_url(&format!("https://{host}")).ok_or_else(not)?;
        let test = azul_storage::operator::is_this_computer(&named);
        let token_server = format!("{}://{host}", if test { "http" } else { "https" });
        let link = OperatorLink {
            token_server,
            id: id.to_string(),
        };
        // The rules of a card's address, before anything is asked there.
        link.trust()?;
        Ok(link)
    }

    /// The link as [`OperatorLink::read`] takes it, made of what was read: nothing of the text it came from is in it.
    #[must_use]
    pub fn text(&self) -> String {
        let host = self
            .token_server
            .split_once("://")
            .map_or("", |(_, host)| host);
        format!("{LINK_PREFIX}{host}#{}", self.id)
    }

    /// The one host the card is fetched from, for the transport of that request: nothing else is known of the operator
    /// yet.
    ///
    /// # Errors
    ///
    /// [`CardError::Refused`] for an address no card may name.
    pub fn trust(&self) -> Result<OperatorTrust, CardError> {
        let test = host_of_url(&self.token_server)
            .is_some_and(|host| azul_storage::operator::is_this_computer(&host));
        OperatorTrust::new(&self.id, "", &self.token_server, &[], test, Vec::new())
            .map_err(CardError::Refused)
    }

    /// The operator of `card`, which was fetched for this link.
    ///
    /// # Errors
    ///
    /// As [`Operator::read`], and [`CardError::AnotherOperator`] when the card is another operator's.
    pub fn take(&self, card: &str) -> Result<Operator, CardError> {
        let operator = Operator::read(card)?;
        if operator.id() != self.id {
            return Err(CardError::AnotherOperator {
                wanted: fingerprint(&self.id),
                got: operator.fingerprint(),
            });
        }
        Ok(operator)
    }
}

/// What this device keeps of an operator the person added, in the keyring beside the drive tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub id: String,
    pub serial: u64,
    /// For the sentence "the card of X is missing".
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    /// A short hash of what the card says ([`Operator::mark`]): the card the person confirmed, not another one its
    /// operator signed under the same number.
    pub card: String,
}

impl Pin {
    /// The pin of `operator`.
    #[must_use]
    pub fn of(operator: &Operator) -> Pin {
        Pin {
            id: operator.id().to_string(),
            serial: operator.serial(),
            name: operator.name().to_string(),
            test: operator.is_test(),
            card: operator.mark().to_string(),
        }
    }
}

/// The pins' text in the keyring.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    pub version: u32,
    pub pins: Vec<Pin>,
}

impl Pins {
    /// Reads the keyring's text; none: no operator was added.
    ///
    /// # Errors
    ///
    /// A text that is not a list of pins: nothing is guessed from it.
    pub fn read(text: Option<&str>) -> Result<Pins, String> {
        let Some(text) = text else {
            return Ok(Pins {
                version: 1,
                pins: Vec::new(),
            });
        };
        let pins: Pins = serde_json::from_str(text)
            .map_err(|_| String::from("the keyring's list of storage operators does not read"))?;
        let sound = pins.version == 1
            && pins.pins.len() <= MAX_OPERATORS
            && pins
                .pins
                .iter()
                .all(|pin| is_operator_id(&pin.id) && pin.card.len() == MARK_HEX)
            && pins
                .pins
                .iter()
                .enumerate()
                .all(|(at, pin)| pins.pins[..at].iter().all(|p| p.id != pin.id));
        if sound {
            Ok(pins)
        } else {
            Err(String::from(
                "the keyring's list of storage operators does not read",
            ))
        }
    }

    /// The text for the keyring.
    #[must_use]
    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The pin of the operator `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Pin> {
        self.pins.iter().find(|pin| pin.id == id)
    }
}

/// What a card means for the operators on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adding {
    /// An operator this computer does not know.
    New,
    /// The card it has already.
    Same,
    /// A newer card of an operator it knows.
    Newer,
}

/// Judges `offered` against the operators in `pins`. A card with an operator's id is that operator's (its signature
/// says so): a higher number replaces the card, a lower one is refused. A card with another id never replaces one,
/// and is refused when its name reads like a known one's.
///
/// # Errors
///
/// [`CardError::Older`], [`CardError::SameNumber`], [`CardError::NameTaken`], [`CardError::Full`].
pub fn judge(offered: &Operator, pins: &Pins) -> Result<Adding, CardError> {
    let read = skeleton(offered.name());
    if let Some(other) = pins
        .pins
        .iter()
        .find(|pin| pin.id != offered.id() && skeleton(&pin.name) == read)
    {
        return Err(CardError::NameTaken {
            name: offered.name().to_string(),
            theirs: format!("\"{}\" ({})", other.name, fingerprint(&other.id)),
        });
    }
    match pins.get(offered.id()) {
        Some(pin) if offered.serial() < pin.serial => Err(CardError::Older {
            have: pin.serial,
            offered: offered.serial(),
        }),
        Some(pin) if offered.serial() == pin.serial && offered.mark() == pin.card => {
            Ok(Adding::Same)
        }
        Some(pin) if offered.serial() == pin.serial => Err(CardError::SameNumber(pin.serial)),
        Some(_) => Ok(Adding::Newer),
        None if pins.pins.len() >= MAX_OPERATORS => Err(CardError::Full),
        None => Ok(Adding::New),
    }
}

#[cfg(test)]
#[path = "operators_test.rs"]
mod operators_test;
