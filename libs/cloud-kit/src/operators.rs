//! Storage operators beside Azlin on this device: which operator a drive token belongs to, the operators the person
//! added, and the fetch of a card.
//!
//! **A drive token names its operator itself.** The text the keyring keeps for a drive of another operator is
//! `op:<operator id>:dt_...` ([`bind`]); a token without that is Azlin's. The text is written by this kit when the
//! token arrives, from the operator the transport was made for, never from what a server says. The token server's
//! client is the one place that takes the name off again, and it does so only when it talks to that operator
//! ([`crate::TokenServer`]): a token of one operator is refused before anything is sent to another. So a process that
//! writes `drives.json`, the shared config, the environment or the stored cards chooses no destination for a token:
//! the destination is in the same secret as the token.
//!
//! **What the person added** ([`OperatorStore`]) is in two places. The keyring has the pins - the id of each operator
//! and the number of the card that was confirmed. The cards are a plain file; one is used only when its signature is
//! right, its id is pinned and its number is the pinned one. A file that was changed, or a card that is missing, ends
//! in [`OperatorProblem`]; it never ends at another server.

use std::{fmt, io::Read as _, path::PathBuf, sync::Arc};

pub use azul_appkit_config::operators::{
    check_name, fingerprint, skeleton, Adding, CardError, Operator, OperatorLink, Pin, LINK_PREFIX,
    MAX_CARD_BYTES,
};
use azul_appkit_config::operators::{
    is_operator_id, judge, test_cluster_card, Pins, CARD_PATH, MAX_OPERATORS,
};
use azul_storage::{
    keyring::KeyringStore, operator::OperatorTrust, CallLimits, HttpCall, Method, Transport,
};
use serde::{Deserialize, Serialize};

use crate::{
    error::{CloudError, CloudResult},
    state::write_json,
    token::TokenError,
};

/// What a drive token of another operator starts with.
const BOUND: &str = "op:";
/// The keyring entry of the pins, beside the open checkouts'.
pub const PINS_KEY: &str = "azcloud/operators";
/// The file of the cards, beside the state it belongs to.
pub const CARDS_FILE: &str = "operators.json";
/// The `format` of that file.
pub const CARDS_FORMAT: &str = "azcloud.operator-cards";
/// The most the cards' file may weigh: two cards for each operator while one replaces the other.
const MAX_CARDS_BYTES: u64 = (2 * MAX_OPERATORS * (MAX_CARD_BYTES + 1024)) as u64;

// ==== The token and its operator ====

/// `token` as this device keeps it: with the id of its operator, or as it is when it is Azlin's.
#[must_use]
pub fn bind(operator: Option<&str>, token: &str) -> String {
    match operator {
        Some(id) => format!("{BOUND}{id}:{}", token.trim()),
        None => token.trim().to_string(),
    }
}

/// The operator a kept token names (`None`: Azlin) and the token as its token server knows it.
///
/// # Errors
///
/// A text that starts like a bound token and is none: whose it is cannot be said, so it is sent to nobody.
pub fn split(kept: &str) -> Result<(Option<&str>, &str), TokenError> {
    let kept = kept.trim();
    let Some(rest) = kept.strip_prefix(BOUND) else {
        return Ok((None, kept));
    };
    match rest.split_once(':') {
        Some((id, token))
            if is_operator_id(id) && !token.is_empty() && !token.starts_with(BOUND) =>
        {
            Ok((Some(id), token))
        }
        _ => Err(TokenError::Config(String::from(
            "The drive's token is damaged: it does not say whose it is.",
        ))),
    }
}

/// Whether a server's own token text starts as only this device's may: it would name an operator of its choice.
#[must_use]
pub(crate) fn names_an_operator(token: &str) -> bool {
    token.trim().starts_with(BOUND)
}

/// The family a kept drive token is of (`dt_<family>.<generation>.<random>`): not secret, the random part is.
#[must_use]
pub fn family_of(kept: &str) -> Option<&str> {
    let (_, token) = split(kept).ok()?;
    token.strip_prefix("dt_")?.split('.').next()
}

// ==== The operators the person added ====

/// Why the operator of a drive cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorProblem {
    /// Nobody added this operator on this computer.
    NotAdded { id: String },
    /// It was added, and its card is not the confirmed one any more: the file was changed or removed.
    CardMissing { id: String, name: String },
    /// The keyring or the file could not be read.
    Unreadable(CloudError),
}

impl OperatorProblem {
    /// The five groups of the operator that is asked for, when one is.
    #[must_use]
    pub fn fingerprint(&self) -> Option<String> {
        match self {
            OperatorProblem::NotAdded { id } | OperatorProblem::CardMissing { id, .. } => {
                Some(fingerprint(id))
            }
            OperatorProblem::Unreadable(_) => None,
        }
    }
}

impl fmt::Display for OperatorProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OperatorProblem::NotAdded { id } => write!(
                f,
                "this drive is from a storage operator that is not on this computer ({}). Add the operator's card first",
                fingerprint(id)
            ),
            OperatorProblem::CardMissing { id, name } => write!(
                f,
                "the card of the storage operator \"{name}\" ({}) is missing or was changed. Add the card again",
                fingerprint(id)
            ),
            OperatorProblem::Unreadable(why) => write!(f, "the storage operators of this computer cannot be read: {why}"),
        }
    }
}

impl std::error::Error for OperatorProblem {}

impl From<OperatorProblem> for CloudError {
    fn from(problem: OperatorProblem) -> CloudError {
        match problem {
            OperatorProblem::Unreadable(why) => why,
            other => CloudError::failed(other.to_string()),
        }
    }
}

/// An operator of the list: its pin, and its card when that is the confirmed one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub pin: Pin,
    pub card: Option<Operator>,
}

#[derive(Default, Serialize, Deserialize)]
struct CardsFile {
    format: String,
    version: u32,
    cards: Vec<String>,
}

/// The storage operators of one keyring: the pins in it, the cards in a file.
#[derive(Clone)]
pub struct OperatorStore {
    keyring: Arc<dyn KeyringStore>,
    file: PathBuf,
}

impl fmt::Debug for OperatorStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OperatorStore")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl OperatorStore {
    /// The operators whose pins `keyring` keeps and whose cards are in `file`.
    #[must_use]
    pub fn new(keyring: Arc<dyn KeyringStore>, file: PathBuf) -> OperatorStore {
        OperatorStore { keyring, file }
    }

    fn pins(&self) -> CloudResult<Pins> {
        let text = self.keyring.get(PINS_KEY)?;
        Pins::read(text.as_deref()).map_err(CloudError::failed)
    }

    /// The cards of the file that read and whose signatures are right; no file: none. What does not read is passed over:
    /// the file is not trusted, and an operator without its card says so.
    fn cards(&self) -> CloudResult<Vec<Operator>> {
        let file = match std::fs::File::open(&self.file) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(CloudError::Io(format!("{}: {e}", self.file.display()))),
        };
        let mut text = Vec::new();
        file.take(MAX_CARDS_BYTES + 1)
            .read_to_end(&mut text)
            .map_err(|e| CloudError::Io(format!("{}: {e}", self.file.display())))?;
        if text.len() as u64 > MAX_CARDS_BYTES {
            return Ok(Vec::new());
        }
        let file: CardsFile = serde_json::from_slice(&text).unwrap_or_default();
        if file.format != CARDS_FORMAT {
            return Ok(Vec::new());
        }
        Ok(file
            .cards
            .iter()
            .take(2 * MAX_OPERATORS)
            .filter_map(|card| Operator::read(card).ok())
            .collect())
    }

    fn write_cards(&self, cards: &[&Operator]) -> CloudResult<()> {
        let file = CardsFile {
            format: CARDS_FORMAT.to_string(),
            version: 1,
            cards: cards.iter().map(|card| card.text().to_string()).collect(),
        };
        write_json(&self.file, &file, false)
    }

    /// Every operator the person added, in the order of the adding.
    ///
    /// # Errors
    ///
    /// The keyring or the file cannot be read, or the pins do not read.
    pub fn list(&self) -> CloudResult<Vec<Listed>> {
        let pins = self.pins()?;
        let cards = self.cards()?;
        Ok(pins
            .pins
            .into_iter()
            .map(|pin| Listed {
                card: confirmed(&cards, &pin).cloned(),
                pin,
            })
            .collect())
    }

    /// The operator `id` (64 hex digits), with its confirmed card.
    ///
    /// # Errors
    ///
    /// [`OperatorProblem`]: the question for the person. There is no other server to ask instead.
    pub fn get(&self, id: &str) -> Result<Operator, OperatorProblem> {
        let pins = self.pins().map_err(OperatorProblem::Unreadable)?;
        let Some(pin) = pins.get(id) else {
            return Err(OperatorProblem::NotAdded { id: id.to_string() });
        };
        let cards = self.cards().map_err(OperatorProblem::Unreadable)?;
        confirmed(&cards, pin)
            .cloned()
            .ok_or_else(|| OperatorProblem::CardMissing {
                id: pin.id.clone(),
                name: pin.name.clone(),
            })
    }

    /// The operator the person means with `words`: its id, its fingerprint or its name.
    ///
    /// # Errors
    ///
    /// None, or more than one, is meant; its card is missing; the keyring cannot be read.
    pub fn find(&self, words: &str) -> CloudResult<Operator> {
        let words = words.trim();
        let same = |pin: &Pin| {
            pin.id == words
                || fingerprint(&pin.id).eq_ignore_ascii_case(words)
                || (!skeleton(words).is_empty() && skeleton(&pin.name) == skeleton(words))
        };
        let pins = self.pins()?;
        let mut found = pins.pins.iter().filter(|pin| same(pin));
        match (found.next(), found.next()) {
            (Some(pin), None) => Ok(self.get(&pin.id)?),
            (None, _) => Err(CloudError::failed(format!(
                "no storage operator \"{words}\" is on this computer"
            ))),
            _ => Err(CloudError::failed(format!(
                "\"{words}\" is more than one storage operator: say its fingerprint"
            ))),
        }
    }

    /// What adding `offered` would do: shown to the person before [`OperatorStore::add`].
    ///
    /// # Errors
    ///
    /// The card is refused ([`CardError`], as its sentence); the keyring cannot be read.
    pub fn judge(&self, offered: &Operator) -> CloudResult<Adding> {
        judge(offered, &self.pins()?).map_err(refused)
    }

    /// Adds `offered`, which the person has confirmed, or takes it as the newer card of an operator that is here.
    ///
    /// # Errors
    ///
    /// As [`OperatorStore::judge`]; the file or the keyring does not take it (nothing changes then).
    pub fn add(&self, offered: &Operator) -> CloudResult<Adding> {
        let _held = self.keyring.hold(PINS_KEY)?;
        let mut pins = self.pins()?;
        let adding = judge(offered, &pins).map_err(refused)?;
        let cards = self.cards()?;
        // The new card beside the old one first, then the pin, then without the old one: a stop in between leaves the
        // operator with the card that is pinned.
        let mut both: Vec<&Operator> = kept(&cards, &pins);
        if !both.iter().any(|card| *card == offered) {
            both.push(offered);
        }
        self.write_cards(&both)?;
        match pins.pins.iter_mut().find(|pin| pin.id == offered.id()) {
            Some(pin) => *pin = Pin::of(offered),
            None => pins.pins.push(Pin::of(offered)),
        }
        self.keyring.set(PINS_KEY, &pins.text())?;
        let left: Vec<&Operator> = both
            .into_iter()
            .filter(|card| is_pinned(card, &pins))
            .collect();
        self.write_cards(&left)?;
        Ok(adding)
    }

    /// Takes the operator `id` off this computer. Its drives stay on their lists and stop until its card is added
    /// again. Whether it was there.
    ///
    /// # Errors
    ///
    /// The keyring or the file cannot be read or written.
    pub fn remove(&self, id: &str) -> CloudResult<bool> {
        let _held = self.keyring.hold(PINS_KEY)?;
        let mut pins = self.pins()?;
        let before = pins.pins.len();
        pins.pins.retain(|pin| pin.id != id);
        if pins.pins.len() == before {
            return Ok(false);
        }
        self.keyring.set(PINS_KEY, &pins.text())?;
        let cards = self.cards()?;
        self.write_cards(&kept(&cards, &pins))?;
        Ok(true)
    }
}

fn refused(why: CardError) -> CloudError {
    CloudError::failed(why.to_string())
}

/// The card of `cards` the person confirmed for `pin`.
fn confirmed<'c>(cards: &'c [Operator], pin: &Pin) -> Option<&'c Operator> {
    cards.iter().find(|card| Pin::of(card) == *pin)
}

fn is_pinned(card: &Operator, pins: &Pins) -> bool {
    pins.get(card.id()).is_some_and(|pin| Pin::of(card) == *pin)
}

fn kept<'c>(cards: &'c [Operator], pins: &Pins) -> Vec<&'c Operator> {
    pins.pins
        .iter()
        .filter_map(|pin| confirmed(cards, pin))
        .collect()
}

/// The test cluster at `address` as an operator of this computer
/// ([`azul_appkit_config::operators::test_cluster_card`]): made when the person presses "Use the test cluster", and
/// added with [`OperatorStore::add`] like every other one.
///
/// # Errors
///
/// An address that is not this computer; a random source that failed.
pub fn test_cluster(address: &str) -> CloudResult<Operator> {
    let card = test_cluster_card(address, &mut azul_crypto::rng::OsRng).map_err(refused)?;
    Operator::read(&card).map_err(refused)
}

/// The network of a link before its card is known: its one host and nothing else, for the transport of [`fetch_card`].
///
/// # Errors
///
/// An address no card may name.
pub fn link_trust(link: &OperatorLink) -> CloudResult<OperatorTrust> {
    link.trust().map_err(refused)
}

/// Fetches the card a link names, through `transport` - one made for [`link_trust`] - and takes it only when it is the
/// card of the operator in the link.
///
/// # Errors
///
/// No answer, an answer that is no card, the card of another operator.
pub fn fetch_card(link: &OperatorLink, transport: &dyn Transport) -> CloudResult<Operator> {
    let call = HttpCall {
        method: Method::Get,
        url: format!("{}{CARD_PATH}", link.token_server),
        headers: vec![(String::from("accept"), String::from("application/json"))],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let reply = transport
        .send(&call)
        .map_err(|why| CloudError::Token(TokenError::Connect(why)))?;
    if !reply.is_success() {
        return Err(CloudError::failed(format!(
            "{} has no operator card (HTTP {})",
            link.token_server, reply.status
        )));
    }
    let text = std::str::from_utf8(&reply.body).map_err(|_| {
        CloudError::failed(format!("{} answered no operator card", link.token_server))
    })?;
    link.take(text).map_err(refused)
}
