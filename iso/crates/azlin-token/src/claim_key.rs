//! The key an order names for its sign-up (`POST /v1/checkout`). The app makes a key pair for each
//! order and sends the public half; once the payment is approved, the drive's sign-up is sealed to
//! it and only the sealed text is kept, so nobody but the app that ordered reads it, this server's
//! own database included.
//!
//! An order names exactly one key, in one of two forms:
//!
//! - `claim_kem`: a suite 3 key (P-384 and ML-KEM-1024), the form every app built now sends. The seal
//!   is azul-crypto's envelope, bound to the checkout ([`azlin_contract::claim_context`]).
//! - `claim_key`: an X25519 key (CLAIM CONTRACT v1, [`azlin_proto::claim`]). The AzDrive published on
//!   9 December 2026 sends it, and it is taken until no published app does.
//!
//! An order with both is refused: it comes from a client that does not know what it asks for. A key is
//! checked in full when the order comes in. A sign-up is sealed after the money arrived, and then it
//! must not fail for a key that was never one.
//!
//! The key waits in the order's row until the payment, up to 60 days for cash, and the sealed text for
//! the app up to 120. Both stand there with a token master's MAC behind them ([`kept`]): whoever can
//! write this database puts no key of his own under somebody's order and no other text into an app's
//! hands. One that does not prove itself, or that this build does not read, stops the approval with
//! nothing booked ([`ClaimKey::of_row`]); it is never an order without a key. So a form of key is
//! taken out in two steps: first orders with it are refused, and only when the longest wait is over
//! may this module stop to read it. The same holds for the suite: a deprecated one is sealed to
//! until the orders that named it are gone.

use azlin_contract::{claim_context, CLAIM_KEM_FIELD, CLAIM_KEY_FIELD};
use azlin_proto::hrana::{HttpPost, Stmt, Tx};
use azlin_proto::master::MasterKey;
use azlin_proto::{args, claim, rowsig};
use azul_crypto::ids::SuiteId;
use azul_crypto::kem::{kem_public_len, KemPublic};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::seal::seal_to;
use serde_json::Value;

use crate::credits::Now;
use crate::{db_err, log_err, tx_err, Response, Service};

/// The bytes of the suite number in front of a suite 3 key.
const SUITE_LEN: usize = 2;

/// The public half of an order's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimKey {
    Strong(KemPublic),
    X25519([u8; claim::KEY_LEN]),
}

impl ClaimKey {
    /// The one key the order `body` names.
    ///
    /// # Errors
    ///
    /// 400 `claim_key_required`: none, both, or one that is no key.
    pub fn of_order(body: &Value) -> Result<ClaimKey, Response> {
        let named = |field: &str| body.get(field).filter(|v| !v.is_null());
        let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
        let key = match (named(CLAIM_KEM_FIELD), named(CLAIM_KEY_FIELD)) {
            (Some(k), None) => strong(&text(k)).map(ClaimKey::Strong),
            (None, Some(k)) => claim::parse_key(&text(k))
                .map(ClaimKey::X25519)
                .map_err(|e| e.to_string()),
            (None, None) => Err(format!(
                "an order names the key its sign-up is sealed to ({CLAIM_KEM_FIELD})"
            )),
            (Some(_), Some(_)) => Err(format!(
                "an order names one key: {CLAIM_KEM_FIELD} or {CLAIM_KEY_FIELD}, not both"
            )),
        };
        key.map_err(|why| Response::error(400, "claim_key_required", why))
    }

    /// The text the order named, whose length tells the two forms apart.
    pub fn text(&self) -> String {
        match self {
            ClaimKey::Strong(public) => {
                azlin_proto::b64(&[&public.suite.0.to_be_bytes()[..], &public.bytes].concat())
            }
            ClaimKey::X25519(key) => azlin_proto::b64(key),
        }
    }

    fn read(text: &str) -> Option<ClaimKey> {
        claim::parse_key(text)
            .map(ClaimKey::X25519)
            .ok()
            .or_else(|| strong(text).map(ClaimKey::Strong).ok())
    }

    /// The key as the row of the checkout `id` keeps it until the approval ([`ClaimKey::of_row`]).
    pub fn to_row(&self, master: &MasterKey, id: &str) -> String {
        kept(master, KEY, id, &self.text())
    }

    /// The key the row of the checkout `id` keeps; none when no master of this server proves it, or
    /// when it is no key this build reads.
    pub fn of_row(masters: &[MasterKey], id: &str, row: &str) -> Option<ClaimKey> {
        proven(masters, KEY, id, row).and_then(ClaimKey::read)
    }

    /// `signup` sealed to this key for `checkout_id`, as the app opens it: standard base64.
    pub fn seal(&self, checkout_id: &str, signup: &[u8]) -> Result<String, Response> {
        let sealed = match self {
            ClaimKey::Strong(public) => seal_to(
                &Policy::strongest(),
                public,
                &claim_context(checkout_id),
                signup,
                &mut OsRng,
            )
            .map(|bytes| azlin_proto::b64(&bytes))
            .map_err(|e| e.to_string()),
            ClaimKey::X25519(key) => {
                claim::seal(key, checkout_id, signup).map_err(|e| e.to_string())
            }
        };
        sealed.map_err(|e| {
            log_err(&format!("a sign-up was not sealed: {e}"));
            Response::error(500, "internal", "the sign-up was not sealed")
        })
    }
}

/// A suite 3 key from its text: the suite number, big endian, and the bundle of exactly its length,
/// each of its two public keys a valid one.
fn strong(text: &str) -> Result<KemPublic, String> {
    let why = || {
        format!(
            "{CLAIM_KEM_FIELD} is the standard base64 of a suite number and its public key bundle"
        )
    };
    let len = SUITE_LEN + kem_public_len(SUITE_STRONG_1024).map_err(|e| e.to_string())?;
    // base64 of `len` bytes, and not a megabyte decoded to be refused
    if text.len() > len.div_ceil(3) * 4 {
        return Err(why());
    }
    let bytes = azlin_proto::b64_decode(text).ok_or_else(why)?;
    let (suite, bundle) = bytes.split_first_chunk::<SUITE_LEN>().ok_or_else(why)?;
    let suite = SuiteId(u16::from_be_bytes(*suite));
    if suite != SUITE_STRONG_1024 {
        return Err(format!(
            "a sign-up is sealed under suite {}, not {}",
            SUITE_STRONG_1024.0, suite.0
        ));
    }
    let public = KemPublic {
        suite,
        bytes: bundle.to_vec(),
    };
    public
        .validate()
        .map_err(|_| format!("{CLAIM_KEM_FIELD} holds no valid public key"))?;
    Ok(public)
}

/// The two texts of an order that stand in the payment side's database, by the name in their MAC.
const KEY: &str = "checkouts.claim_key";
pub(crate) const SEALED: &str = "signup_handoff.sealed";

/// `text` of the checkout `id` as its row keeps it: with this server's MAC behind it.
pub(crate) fn kept(master: &MasterKey, what: &'static str, id: &str, text: &str) -> String {
    let mac = rowsig::row_mac(master, &msg(what, id, text));
    format!("{text} {mac}")
}

/// The text a row keeps for the checkout `id`; none when no master of this server wrote it there.
pub(crate) fn proven<'a>(
    masters: &[MasterKey],
    what: &'static str,
    id: &str,
    row: &'a str,
) -> Option<&'a str> {
    let (text, mac) = row.split_once(' ')?;
    rowsig::mac_ok(masters, &msg(what, id, text), Some(mac)).then_some(text)
}

fn msg(what: &'static str, id: &str, text: &str) -> Vec<u8> {
    rowsig::Msg::new(what).text(id).text(text).bytes()
}

/// The answer when a row's text does not prove itself: a server error, which a provider sends again
/// until somebody has looked, and never a refusal, which it does not.
pub(crate) fn unproven(what: &str) -> Response {
    log_err(&format!(
        "{what} of an order does not read under a token master of this server; nothing was booked or handed out"
    ));
    Response::error(
        500,
        "internal",
        "this order has to be looked at; nothing was changed",
    )
}

/// The rows of one transaction that proves them again (a sealed sign-up has four kilobytes), and the
/// transactions of one tick for each table. A master that was replaced counts for thirteen hours more
/// (`azlin_proto::master::DEFAULT_OVERLAP_SECS`), which is 156 ticks.
const AGAIN: i64 = 50;
const ROUNDS: usize = 4;

/// The tick's part: every key and every sealed sign-up that stands under an earlier token master is
/// proven while that one still counts, and MAC'd by the one in use. An order by cash waits for sixty
/// days and a sign-up for its app up to 120: a master that is replaced meanwhile ends neither.
pub(crate) async fn prove_again<H: HttpPost>(svc: &Service<H>, now: Now) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let masters = svc.verifying_masters(now.get()).await?;
    let current = format!("% g{}:%", master.gen);
    for (what, select, update) in [
        (
            KEY,
            "select id, claim_key as text from checkouts where claim_key is not null and claim_key not like ? order by random() limit ?",
            "update checkouts set claim_key = ? where id = ? and claim_key = ?",
        ),
        (
            SEALED,
            "select checkout_id as id, sealed as text from signup_handoff where sealed not like ? order by random() limit ?",
            "update signup_handoff set sealed = ? where checkout_id = ? and sealed = ?",
        ),
    ] {
        for _ in 0..ROUNDS {
            let a = args![current.as_str(), AGAIN];
            let rows = svc.dbs.biz.query(select, a).await.map_err(db_err)?;
            let mut tx = Tx::new();
            for r in rows.iter() {
                let (id, old) = (r.str("id"), r.str("text"));
                // one that does not prove itself stays as it is and is said ([`problem`])
                if let Some(text) = proven(&masters, what, &id, &old) {
                    let new = kept(&master, what, &id, text);
                    tx.push(Stmt::new(update, args![new, id, old]));
                }
            }
            if tx.is_empty() {
                break;
            }
            svc.dbs.biz.commit(&tx).await.map_err(tx_err)?;
        }
    }
    Ok(())
}

/// How many of the orders that wait are looked at in one tick.
const LOOKS: i64 = 50;

/// The tick's part: whether an order waits for its payment with a key that could not be sealed to when
/// it comes. The operator hears it before the customer pays.
pub(crate) async fn problem<H: HttpPost>(svc: &Service<H>, now: Now) -> Option<String> {
    let sql = "select id, claim_key from checkouts where claim_key is not null and status in ('pending', 'awaiting_cash') order by random() limit ?";
    let rows = match svc.dbs.biz.query(sql, args![LOOKS]).await {
        Ok(rows) => rows,
        Err(e) => return Some(format!("the waiting orders were not read: {e}")),
    };
    let masters = match svc.verifying_masters(now.get()).await {
        Ok(masters) => masters,
        Err(_) => return Some("the token masters were not read".into()),
    };
    let bad = rows
        .iter()
        .filter(|r| ClaimKey::of_row(&masters, &r.str("id"), &r.str("claim_key")).is_none())
        .count();
    (bad > 0).then(|| {
        format!("{bad} waiting order(s) have a key this server does not read: once paid, no drive could be handed out (a token master was retired, or this build is older than the one that took them)")
    })
}

/// The sealed sign-up the row of the checkout `id` keeps, for the app that polls; none once it was
/// purged. A database without the table is behind the code and says so (503), and is no approved
/// checkout without a drive (REVIEW28 X-AR3-N6).
pub(crate) async fn sealed_text<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: Now,
) -> Result<Option<String>, Response> {
    let sql = "select sealed from signup_handoff where checkout_id = ?";
    let rows = svc.dbs.biz.query(sql, args![id]).await.map_err(db_err)?;
    let Some(row) = rows.first().map(|r| r.str("sealed")) else {
        return Ok(None);
    };
    let masters = svc.verifying_masters(now.get()).await?;
    proven(&masters, SEALED, id, &row)
        .map(|text| Some(text.to_string()))
        .ok_or_else(|| unproven("the sealed sign-up"))
}
