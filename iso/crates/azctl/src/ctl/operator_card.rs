//! `azctl operator-card`: the card a customer adds this storage service with, in AzDrive, azdrive and the Sync SDK.
//!
//! Azlin's own service is built into the apps. Every other operator gives its customers a signed card: its name, the
//! address of its token server, the hosts of its storage and the key its prices are signed with. The apps know the
//! operator by the hash of the card's public key, so whoever answers at the address later cannot be anyone else, and a
//! move to another address takes a new card signed with the same key. The reader is azul's
//! `libs/appkit-config/src/operators.rs`; it says what each field may hold. This module writes that format and nothing
//! else of it.
//!
//! The key is made on the first `publish` and lives in this keychain as `<env>/operator-card-key`. It signs cards and
//! nothing else. Losing it means every customer has to add a new card by hand; whoever steals it can move them to
//! another server. The card itself is public: it is stored in `tax_settings` (the operator's choices the token
//! server reads) under `operator_card`, and `GET /v1/operator` hands it out.

use anyhow::{anyhow, bail};
use azlin_proto::args;
use azlin_token::tiers::{MAX_OPERATOR_CARD, OPERATOR_CARD_KEY};
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::{OsRng, Rng};
use azul_crypto::sig::{self, SigningKeys};
use azul_crypto::Policy;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};

use azinit::util::now;

use super::config::secret_name;
use super::control::Ctl;
use super::{keychain, map, out};

/// The domain of a card's signature, and the words the id is hashed with (the reader's constants).
const CARD_DOMAIN: &str = "azlin-operator-card-v1";
const ID_WORDS: &[u8] = b"azlin-operator-id-v1";

/// The most price keys that a reader takes on one card. azctl names one: the map key that has signed the price lists. One is 3,500
/// characters long.
const MAX_PRICE_KEYS: usize = 3;

/// What the operator says of itself.
#[derive(Debug, Clone, Default)]
pub struct Words {
    pub name: String,
    /// `https://token.example.com`
    pub token_server: String,
    /// `.nodes.example.com`: every name below it; `s3.example.com`: that one.
    pub hosts: Vec<String>,
    pub contact: String,
}

/// The card and what a person compares of it.
#[derive(Debug, Clone, Serialize)]
pub struct CardDoc {
    pub name: String,
    pub token_server: String,
    pub serial: i64,
    /// Five groups of four digits: what the operator tells its customers beside the card.
    pub fingerprint: String,
    /// The short form for a web page or a QR code.
    pub link: String,
    #[serde(skip)]
    pub text: String,
}

/// The card in the database is somebody else's.
pub(super) const NOT_OWN: &str = "the card in the database is not signed with this keychain's key: do not give it to anybody; `azctl operator-card publish` stores your own again";

fn key_name(env: &str) -> String {
    secret_name(env, "operator-card-key")
}

/// The key's entry read back.
fn keys_from(entry: &str) -> anyhow::Result<SigningKeys> {
    let seed = zeroize::Zeroizing::new(
        STANDARD
            .decode(entry.trim())
            .map_err(|_| anyhow!("the operator card key in the keychain is damaged"))?,
    );
    SigningKeys::from_bytes(SUITE_STRONG_1024, &seed)
        .map_err(|_| anyhow!("the operator card key in the keychain is damaged"))
}

/// The key of this environment's cards, made when the keychain says it holds none. Whether it is new.
fn key_of(env: &str) -> anyhow::Result<(SigningKeys, bool)> {
    let name = key_name(env);
    match keychain::seen(&name, "the operator card key")? {
        keychain::Seen::Found(entry, _) => Ok((keys_from(&entry)?, false)),
        keychain::Seen::Absent(none) => {
            let (_, keys) = sig::sig_keygen(SUITE_STRONG_1024, &mut OsRng)
                .map_err(|e| anyhow!("no key was made: {e}"))?;
            keychain::create(none, &name, &STANDARD.encode(keys.to_bytes()))
                .map_err(|e| anyhow!("the keychain did not take the operator card key: {e}"))?;
            Ok((keys, true))
        }
    }
}

/// The id of the operator whose public keys are `public`: 64 hex digits.
fn id_of(public: &[u8]) -> String {
    let suite = SUITE_STRONG_1024.0.to_be_bytes();
    hex::encode(&azul_crypto::hash::sha384_parts(&[ID_WORDS, &suite, public])[..32])
}

fn fingerprint(id: &str) -> String {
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

/// Whether `url` is on this computer under one of the names the apps take for it.
fn is_this_computer(url: &str) -> bool {
    let host = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

/// The card of `words`, number `serial`, naming the price keys `prices`, signed with `keys`.
///
/// # Errors
///
/// Words no app takes: this side refuses what it can see (an empty name, an address in the clear, a list that is too
/// long); the reader's own rules decide the rest.
pub fn card(
    keys: &SigningKeys,
    words: &Words,
    serial: i64,
    prices: &[(u32, String)],
    rng: &mut dyn Rng,
) -> anyhow::Result<CardDoc> {
    let name = words.name.trim();
    let server = words.token_server.trim().trim_end_matches('/');
    let test = is_this_computer(server);
    if name.chars().count() < 2 || name.chars().count() > 40 {
        bail!("a card has a name of 2 to 40 characters (--name)");
    }
    if name.to_lowercase().contains("azlin") {
        bail!("the apps refuse a card whose name reads like Azlin");
    }
    if !test && !server.starts_with("https://") {
        bail!(
            "the token server is reached over https:// (--token-server https://token.example.com)"
        );
    }
    if words.hosts.len() > 16 || prices.len() > MAX_PRICE_KEYS {
        bail!("a card names at most 16 hosts and {MAX_PRICE_KEYS} price keys");
    }
    let mut body = json!({ "name": name, "token_server": server, "serial": serial });
    if !words.contact.trim().is_empty() {
        body["contact"] = json!(words.contact.trim());
    }
    if test {
        body["test"] = json!(true);
    } else {
        body["hosts"] = json!(words.hosts);
    }
    body["price_keys"] = prices
        .iter()
        .map(|(generation, key)| {
            json!({ "generation": generation, "suite": SUITE_STRONG_1024.0, "key": key })
        })
        .collect::<Vec<Value>>()
        .into();
    let bytes = serde_json::to_vec(&body)?;
    let set = sig::sign(&Policy::strongest(), keys, CARD_DOMAIN, &bytes, rng)
        .map_err(|e| anyhow!("the card could not be signed: {e}"))?;
    let public = keys.verify_keys().to_bytes();
    let text = serde_json::to_string_pretty(&json!({
        "format": "azlin.operator-card",
        "version": 1,
        "suite": SUITE_STRONG_1024.0,
        "body": STANDARD.encode(&bytes),
        "keys": STANDARD.encode(&public),
        "signature": STANDARD.encode(set.to_bytes()),
    }))?;
    if text.len() > MAX_OPERATOR_CARD {
        bail!("the card is longer than an app reads");
    }
    let id = id_of(&public);
    let host = server.split_once("://").map_or(server, |(_, host)| host);
    Ok(CardDoc {
        name: name.to_string(),
        token_server: server.to_string(),
        serial,
        fingerprint: fingerprint(&id),
        link: format!("azlin-operator:{host}#{id}"),
        text,
    })
}

/// The text of the card stored now.
async fn stored_text(ctl: &Ctl) -> anyhow::Result<Option<String>> {
    let rows = ctl
        .client
        .query(
            "select value from tax_settings where key = ?",
            args![OPERATOR_CARD_KEY],
        )
        .await?;
    let text = rows.iter().next().map(|row| row.str("value"));
    Ok(text.filter(|text| !text.is_empty() && text.len() <= MAX_OPERATOR_CARD))
}

/// The card stored now, when this keychain's key signed it; none: none was published. The database is no authority on
/// it: whoever writes there could put in his own card, and the operator would tell its customers his fingerprint.
///
/// # Errors
/// This keychain holds no key of an operator's card, or the card is of another key.
pub async fn stored(ctl: &Ctl, env: &str) -> anyhow::Result<Option<CardDoc>> {
    let Some(text) = stored_text(ctl).await? else {
        return Ok(None);
    };
    let refuse = |why: &str| out::err(out::REFUSED, why.to_string());
    match keychain::seen(&key_name(env), "the operator card key")? {
        keychain::Seen::Found(entry, _) if own_body(&keys_from(&entry)?, &text).is_some() => {}
        keychain::Seen::Found(..) => {
            return Err(refuse(NOT_OWN));
        }
        keychain::Seen::Absent(_) => {
            return Err(refuse("this keychain holds no key of an operator's card, so nobody can say whose the card in the database is: run it on the computer that published it"));
        }
    }
    let read = |field: &str| -> anyhow::Result<Vec<u8>> {
        let card: Value = serde_json::from_str(&text)?;
        Ok(STANDARD.decode(card[field].as_str().unwrap_or_default())?)
    };
    let body: Value = serde_json::from_slice(&read("body")?)?;
    let id = id_of(&read("keys")?);
    let server = body["token_server"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let host = server
        .split_once("://")
        .map_or(server.as_str(), |(_, host)| host)
        .to_string();
    Ok(Some(CardDoc {
        name: body["name"].as_str().unwrap_or_default().to_string(),
        token_server: server,
        serial: body["serial"].as_i64().unwrap_or(0),
        fingerprint: fingerprint(&id),
        link: format!("azlin-operator:{host}#{id}"),
        text,
    }))
}

/// The body of the card `text`, when `keys` signed it. The database is no authority on what this operator said: whoever
/// writes there could name a price key of his own.
fn own_body(keys: &SigningKeys, text: &str) -> Option<Value> {
    let card: Value = serde_json::from_str(text).ok()?;
    let field = |name: &str| STANDARD.decode(card[name].as_str()?).ok();
    let body = field("body")?;
    let set = sig::SigSet::from_bytes(&field("signature")?, &Policy::strongest().limits).ok()?;
    let good = sig::verify(
        &Policy::strongest(),
        &keys.verify_keys(),
        CARD_DOMAIN,
        &body,
        &set,
    )
    .is_verified();
    good.then(|| serde_json::from_slice(&body).ok()).flatten()
}

/// The name on the card that this keychain's key signed; none: no card was published, or this computer cannot check whose it is.
/// The first map of a cluster takes it as the name of its operator.
///
/// # Errors
/// The database or the keychain cannot be read, or the card stored now is signed by somebody else.
pub async fn published_name(ctl: &Ctl, env: &str) -> anyhow::Result<Option<String>> {
    let Some(text) = stored_text(ctl).await? else {
        return Ok(None);
    };
    match keychain::seen(&key_name(env), "the operator card key")? {
        keychain::Seen::Absent(_) => Ok(None),
        keychain::Seen::Found(entry, _) => match own_body(&keys_from(&entry)?, &text) {
            Some(body) => Ok(body["name"].as_str().map(str::to_string)),
            None => Err(out::err(out::REFUSED, NOT_OWN)),
        },
    }
}

/// `operator-card publish`: a new card with the words given, stored for the token server.
///
/// It names this keychain's map key as the only one for prices. A rotation of that key signs every price list again, so no list needs
/// an older key; and when the older one was stolen, an app that has the new card takes no price from the thief.
pub async fn publish(ctl: &Ctl, env: &str, words: &Words) -> anyhow::Result<(CardDoc, bool)> {
    let own = map::map_key(env).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "no map key in this keychain, and the card names the key the prices are signed with: `azctl map key init`",
        )
    })?;
    let (keys, made) = key_of(env)?;
    // The time counts up by itself and needs no state: a card made later is a newer card.
    let before = stored_text(ctl)
        .await?
        .and_then(|text| own_body(&keys, &text));
    let last = before
        .as_ref()
        .and_then(|body| body["serial"].as_i64())
        .unwrap_or(0);
    let serial = now().max(last.saturating_add(1));
    let doc = card(
        &keys,
        words,
        serial,
        &[(own.gen, own.public().to_string())],
        &mut OsRng,
    )?;
    ctl.client
        .execute(
            "insert into tax_settings(key, value, day) values(?, ?, ?) on conflict(key) do update set value = excluded.value, day = excluded.day",
            args![OPERATOR_CARD_KEY, doc.text.as_str(), now().div_euclid(86_400)],
        )
        .await?;
    Ok((doc, made))
}

/// What became of the card when the map key was replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renewed {
    /// The operator has published none.
    NoCard,
    /// It names the new key.
    Card { serial: i64 },
    /// The key that signs the card is on another computer.
    OtherComputer,
    /// The card in the database is somebody else's. It stays as it is.
    NotOwn,
}

/// Publishes the card once more with the words that it has, so that it names the map key of now.
///
/// # Errors
/// The database or the keychain does not answer, or as [`publish`].
pub async fn renew(ctl: &Ctl, env: &str) -> anyhow::Result<Renewed> {
    let Some(text) = stored_text(ctl).await? else {
        return Ok(Renewed::NoCard);
    };
    let keys = match keychain::seen(&key_name(env), "the operator card key")? {
        keychain::Seen::Found(entry, _) => keys_from(&entry)?,
        keychain::Seen::Absent(_) => return Ok(Renewed::OtherComputer),
    };
    let Some(body) = own_body(&keys, &text) else {
        return Ok(Renewed::NotOwn);
    };
    let word = |field: &str| body[field].as_str().unwrap_or_default().to_string();
    let hosts = body["hosts"].as_array().into_iter().flatten();
    let words = Words {
        name: word("name"),
        token_server: word("token_server"),
        hosts: hosts
            .filter_map(|host| host.as_str().map(str::to_string))
            .collect(),
        contact: word("contact"),
    };
    let (card, _) = publish(ctl, env, &words).await?;
    Ok(Renewed::Card {
        serial: card.serial,
    })
}

#[cfg(test)]
#[path = "operator_card_tests.rs"]
mod tests;
