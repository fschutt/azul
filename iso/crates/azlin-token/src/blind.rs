//! Blind-signed period tokens (D37, §18.2; RFC 9474 via `blind-rsa-signatures`): one issuer key per tier
//! and year; a paid checkout gets up to `months` blind signatures at once, in good faith; the drive side
//! redeems a token for one month without learning who paid. No timestamps anywhere (nonce hashes only).

use azlin_contract::{
    IssueAnswer, IssueRefusal, IssueSchedule, RedeemAnswer, RedeemRefusal, Rfc3339, StoredBytes,
    CHANGE_AHEAD_SECS,
};
use azlin_proto::args;
use azlin_proto::hrana::{HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::units::UnixSecs;
use blind_rsa_signatures::{
    BlindSignature, BlindingResult, DefaultRng, KeyPair, MessageRandomizer, PublicKey, Randomized,
    SecretKey, Sha384, Signature, PSS,
};
use serde_json::json;

use crate::money_seal::{Sale, Spend};
use crate::{db_err, drives, money_seal, tiers, ApiResult, Request, Response, Service};

pub type Pk = PublicKey<Sha384, PSS, Randomized>;
pub type Sk = SecretKey<Sha384, PSS, Randomized>;

/// Tokens are redeemable for 26 months (covers a 24-month prepayment); the year is part of the message.
pub const TOKEN_VALID_YEARS: i64 = 3;

pub struct Issuer {
    pub sk: Sk,
    pub pk: Pk,
}

/// The bits of an issuer key. No standard has a blind signature that holds against a quantum computer, so the RSA key
/// is long, it signs for one year, and its tokens end with [`TOKEN_VALID_YEARS`].
pub const ISSUER_BITS: usize = 4096;

/// The bits of an issuer key of a development server and of the tests, which make many.
pub const DEV_ISSUER_BITS: usize = 2048;

impl Issuer {
    pub fn generate() -> Result<Issuer, String> {
        Self::with_bits(ISSUER_BITS)
    }

    /// A key for a development server ([`DEV_ISSUER_BITS`]). A real one takes none of them.
    pub fn generate_dev() -> Result<Issuer, String> {
        Self::with_bits(DEV_ISSUER_BITS)
    }

    fn with_bits(bits: usize) -> Result<Issuer, String> {
        let kp = KeyPair::<Sha384, PSS, Randomized>::generate(&mut DefaultRng, bits)
            .map_err(|e| e.to_string())?;
        Ok(Issuer {
            sk: kp.sk,
            pk: kp.pk,
        })
    }

    /// The bits of the modulus.
    #[must_use]
    pub fn bits(&self) -> usize {
        self.pk.components().n().len() * 8
    }

    pub fn from_pem(pem: &str) -> Result<Issuer, String> {
        let sk = Sk::from_pem(pem).map_err(|e| e.to_string())?;
        let pk = sk.public_key().map_err(|e| e.to_string())?;
        Ok(Issuer { sk, pk })
    }
    pub fn to_pem(&self) -> Result<String, String> {
        self.sk.to_pem().map_err(|e| e.to_string())
    }
    pub fn public_pem(&self) -> Result<String, String> {
        self.pk.to_pem().map_err(|e| e.to_string())
    }
}

/// The issuer for a tier and year. Issuer keys are made by `azctl token keys` and given to the
/// server (the Worker's `ISSUER_KEYS` secret, the native server's `--issuer-keys`), never made
/// for a request: `GET /v1/tokens/keys` is unauthenticated. A missing one answers 503
/// `issuer_key_missing` until the key is pushed, and the tier is not sold meanwhile
/// ([`tiers::sellable`]).
fn issuer_for<H: HttpPost>(
    svc: &Service<H>,
    tier: &str,
    year: i64,
) -> Result<(String, String), Response> {
    let key = format!("{tier}/{year}");
    {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = st.issuer_keys.get(&key) {
            return Ok((
                key,
                i.public_pem()
                    .map_err(|e| Response::error(500, "internal", e))?,
            ));
        }
    }
    let why = format!("no issuer key {key} on this server yet");
    Err(Response::error(503, "issuer_key_missing", why))
}

/// How long [`keys`] remembers which tiers a paid checkout still owes months of: the question
/// scans `checkouts` (REVIEW28 T1-2), and the route answers anyone. A tier owed but left out of
/// the list for up to this long after an approval is fine, the client asks again.
const OWED_TIERS_TTL: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);

/// `GET /v1/tokens/keys`: the public keys per tier and year (for AzDrive to verify what it
/// finalizes), for every tier a signed ladder sells or sold and every tier a paid checkout still
/// owes months of (a tier retired from the ladders keeps issuing its prepays); the tiers whose
/// key this server lacks are listed under `missing`. Anyone may ask, so a request costs the
/// database next to nothing (REVIEW28 T1-2): the owed tiers are read once a minute per isolate,
/// each key is written once per isolate, and the route is rate limited ([`crate::limits::of`]).
pub async fn keys<H: HttpPost>(svc: &Service<H>, now: i64) -> ApiResult {
    let mut out = Vec::new();
    let mut missing = Vec::new();
    // the clock's year (AZLINSEC17 F31)
    let year = svc.config().issuer_year(now);
    let view = tiers::view(svc, now).await;
    let mut listed = view.issued_tiers();
    listed.extend(owed_tiers(svc, now).await?);
    for tier in listed {
        let (key, pem) = match issuer_for(svc, &tier, year) {
            Ok(k) => k,
            Err(_) => {
                missing.push(tier);
                continue;
            }
        };
        publish(svc, &tier, year, &pem).await?;
        out.push(json!({"tier": tier, "year": year, "key_id": key, "public_key_pem": pem}));
    }
    Ok(Response::json(
        200,
        json!({"keys": out, "missing": missing}),
    ))
}

/// Writes the public key of `tier` and `year` to `issuer_keys` (what `redeem` falls back on and
/// `azctl prices` lists), once per isolate: a key already written is not written again. A rotated
/// key within a year is another PEM and is written.
async fn publish<H: HttpPost>(
    svc: &Service<H>,
    tier: &str,
    year: i64,
    pem: &str,
) -> Result<(), Response> {
    let entry = (tier.to_string(), year, pem.to_string());
    if svc
        .state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .published_keys
        .contains(&entry)
    {
        return Ok(());
    }
    let master = svc.current_master().await?;
    let mac = money_seal::seal(&master, &money_seal::issuer_msg(tier, year, pem));
    svc.dbs
        .accounts
        .execute(
            "insert or replace into issuer_keys(tier, year, pubkey_pem, mac) values(?,?,?,?)",
            args![tier, year, pem, mac],
        )
        .await
        .map_err(db_err)?;
    svc.state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .published_keys
        .insert(entry);
    Ok(())
}

/// The tiers of the approved checkouts with months not issued yet, as read at most
/// [`OWED_TIERS_TTL`] ago (a read that fails is a 503, as before).
async fn owed_tiers<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<Vec<String>, Response> {
    {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, tiers)) = &st.owed_tiers {
            if (0..OWED_TIERS_TTL.to_i64()).contains(&(now - *at)) {
                return Ok(tiers.clone());
            }
        }
    }
    let sql =
        "select distinct tier from checkouts where status = 'approved' and tokens_issued < months";
    let rows = svc.dbs.biz.query(sql, vec![]).await.map_err(db_err)?;
    let owed: Vec<String> = rows
        .iter()
        .map(|r| r.str("tier"))
        .filter(|t| !t.is_empty())
        .collect();
    svc.state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .owed_tiers = Some((now, owed.clone()));
    Ok(owed)
}

/// An issue refused as the contract words it, at its status, with a sentence for logs.
fn refused(refusal: IssueRefusal, why: impl Into<String>) -> Response {
    let mut v =
        serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
    v["message"] = json!(why.into());
    Response::json(refusal.status(), v)
}

/// `POST /v1/tokens/issue {"checkout_id", "issue_key", "key_id", "blinded": ["<base64>", ...]}`:
/// one blind signature per blinded message, without waiting for the debit to settle. A prepay
/// is issued in monthly instalments ([`IssueSchedule`]): the months asked for must be due, so a
/// refund or a chargeback stops the ones not issued yet. The answer names the schedule after it.
pub async fn issue<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let body = req.json();
    let checkout = body
        .get("checkout_id")
        .and_then(|c| c.as_str())
        .ok_or_else(|| refused(IssueRefusal::BadRequest, "checkout_id required"))?;
    let blinded: Vec<String> = body
        .get("blinded")
        .and_then(|b| b.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if blinded.is_empty() || blinded.len() > 24 {
        return Err(refused(
            IssueRefusal::BadRequest,
            "1 to 24 blinded messages",
        ));
    }
    // the issue key from the sealed signup (AZLINSEC17 F24): the checkout id alone, which the
    // payment provider knows, issues nothing
    let issue_key = body
        .get("issue_key")
        .and_then(|k| k.as_str())
        .ok_or_else(|| {
            let why = "issue_key required: period_tokens.issue_key of the sealed signup";
            refused(IssueRefusal::IssueKeyRequired, why)
        })?;
    // the key the messages were blinded for (`key_id` of GET /v1/tokens/keys): the year may turn
    // between the two requests, and a signature by another key would not verify for the client
    let key_id = body
        .get("key_id")
        .and_then(|k| k.as_str())
        .ok_or_else(|| {
            let why = "key_id required: the key the messages are blinded for";
            refused(IssueRefusal::KeyIdRequired, why)
        })?
        .to_string();
    let with_plan = "select status, tier, months, tokens_issued, mandate_ref, issue_key_hash, approved_at, created_at, recurring, recurring_ended, amount_cents, currency, ladder_version, mac from checkouts where id = ?";
    // a database without the plans' columns is behind the code (503), not one where no plan runs:
    // the months a plan adds with each payment would be issued by the schedule of a prepaid
    // checkout (REVIEW28 X-AR3-N6)
    let r = svc
        .dbs
        .biz
        .query(with_plan, args![checkout])
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| refused(IssueRefusal::NoSuchCheckout, "unknown checkout"))?;
    // not approved, or reversed after it (a refund, a chargeback): no more months
    if row.str("status") != "approved" {
        let left = crate::ending::nobody_fetched(&svc.dbs.biz, checkout);
        return Err(if left.await.map_err(db_err)? {
            refused(
                IssueRefusal::NobodyFetched,
                "no app fetched the month for 25 days, so the plan has ended",
            )
        } else {
            refused(IssueRefusal::NotPaid, "the checkout is not approved")
        });
    }
    let kept = row.opt_str("issue_key_hash");
    if !crate::payments::issue_key_ok(kept.as_deref(), Some(issue_key)) {
        return Err(refused(
            IssueRefusal::IssueKeyWrong,
            "not this checkout's issue key",
        ));
    }
    let kept = row.opt_str("mac");
    let sale = Sale::of(checkout, &row);
    money_seal::check(
        svc,
        "a checkout that asks for its months",
        &sale.msg(),
        kept.as_deref(),
        UnixSecs::new(now),
    )
    .await?;
    let request = issue_request_hash(checkout, &key_id, &blinded);
    // the months are counted here and in the other database: the larger number counts, and a request that was
    // counted there before it was cut is not counted again
    let noted = money_seal::issued(svc, checkout, row.i64("tokens_issued")).await?;
    if noted.stopped {
        return Err(refused(IssueRefusal::NotPaid, "the payment was taken back"));
    }
    let tier = row.str("tier");
    let months = row.i64("months");
    let issued = noted.before(&request);
    // the instalments count from the approval (a row from before the column: its creation)
    let approved_at = row
        .opt_i64("approved_at")
        .or_else(|| row.opt_i64("created_at"))
        .unwrap_or(now);
    // a monthly plan that runs adds a month at each payment: paid up, it waits for the next
    let running_plan =
        row.opt_i64("recurring") == Some(1) && row.opt_i64("recurring_ended").is_none();
    let schedule = |issued: i64| {
        let count = |n: i64| u32::try_from(n.max(0)).unwrap_or(u32::MAX);
        if running_plan {
            IssueSchedule::recurring_at(count(months), count(issued), approved_at, now)
        } else {
            IssueSchedule::at(count(months), count(issued), approved_at)
        }
    };
    // the same request again (its answer was lost): the same answer, nothing counted twice
    if let Some((earlier_key, sigs)) = earlier_issue(svc, checkout, &request).await? {
        let public = held_public(svc, &earlier_key);
        return Ok(issue_answer(
            &tier,
            &earlier_key,
            public,
            sigs,
            schedule(noted.months),
        ));
    }
    // §18.2: after a repeated reversal no more tokens go to that mandate (`payments stop-mandate`)
    if let Some(mandate) = row.opt_str("mandate_ref") {
        if crate::payments::mandate_stopped(svc, &mandate).await? {
            let why = "no more period tokens for this payment mandate";
            return Err(refused(IssueRefusal::MandateStopped, why));
        }
    }
    let n = blinded.len() as i64;
    if issued + n > months && running_plan {
        let next = schedule(issued);
        let why = format!(
            "{issued} of {months} paid months issued; the plan's next payment brings the next"
        );
        return Err(refused(IssueRefusal::NotDue { schedule: next }, why));
    }
    if issued + n > months {
        return Err(already_issued(issued, months));
    }
    let due = i64::from(IssueSchedule::due_by(
        u32::try_from(months.max(0)).unwrap_or(u32::MAX),
        approved_at,
        now,
    ));
    if issued + n > due {
        let next = schedule(issued);
        let why = format!(
            "{issued} of {months} months issued; the next from {}",
            next.next_issue_at.as_ref().map_or("-", |at| at.as_str())
        );
        return Err(refused(IssueRefusal::NotDue { schedule: next }, why));
    }
    // this year's key, or last year's while the server still holds it (the year turned between
    // the client's GET /v1/tokens/keys and this request); else nothing is signed or counted
    let year = svc.config().issuer_year(now);
    let named = key_id
        .strip_prefix(&format!("{tier}/"))
        .and_then(|y| y.parse::<i64>().ok());
    let usable = match named {
        Some(y) if y == year => true,
        Some(y) if y == year - 1 => held_public(svc, &key_id).is_some(),
        _ => false,
    };
    let Some(sign_year) = named.filter(|_| usable) else {
        let current = format!("{tier}/{year}");
        let public = held_public(svc, &current);
        let changed = IssueRefusal::KeyChanged {
            key_id: current,
            public_key_pem: public,
        };
        return Err(refused(
            changed,
            "blind the messages for this key (GET /v1/tokens/keys)",
        ));
    };
    let (key_id, public) = issuer_for(svc, &tier, sign_year)?;
    let sigs: Vec<String> = {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        let issuer = st
            .issuer_keys
            .get(&key_id)
            .ok_or_else(|| Response::error(500, "internal", "issuer key"))?;
        let mut out = Vec::new();
        for b in &blinded {
            let raw = azlin_proto::b64_decode(b).ok_or_else(|| {
                refused(IssueRefusal::BadRequest, "blinded message is not base64")
            })?;
            let sig = issuer
                .sk
                .blind_sign(&raw)
                .map_err(|e| refused(IssueRefusal::BadRequest, format!("blind sign: {e}")))?;
            out.push(azlin_proto::b64(&sig));
        }
        out
    };
    // counted and kept in one transaction: the count only while the instalments due allow it
    // (two requests at once never sign a month early), the answer only when the count happened;
    // an identical request that won a race left its answer. An order that ended since it was read gives nothing
    let kept = serde_json::to_string(&sigs)
        .map_err(|e| Response::error(500, "internal", e.to_string()))?;
    let day = now.div_euclid(86_400);
    // in the other database first: a cut after it costs nobody a month, for the same request goes on here
    if !money_seal::count(svc, checkout, &request, n, &noted).await? {
        let why = "another request counted months meanwhile; ask again";
        return Err(refused(IssueRefusal::TryAgain, why));
    }
    let stmts = [
        Stmt::new(crate::schema_table("token_issues"), vec![]),
        Stmt::new(
            "update checkouts set tokens_issued = ? where id = ? and status = 'approved' and tokens_issued <= ? and ? <= ?",
            args![issued + n, checkout, issued, issued + n, due],
        ),
        Stmt::new(
            "insert into token_issues(checkout_id, request_hash, key_id, signatures, day) select ?, ?, ?, ?, ? where changes() = 1",
            args![checkout, request.clone(), key_id.clone(), kept, day],
        ),
    ];
    match svc.dbs.biz.transaction(&stmts).await {
        Ok(done) if done.get(2).map_or(0, |r| r.affected_rows) == 1 => {}
        // another request counted months in between: asked again, it is told where they stand
        Ok(_) => {
            let why = "another request counted months meanwhile; ask again";
            return Err(refused(IssueRefusal::TryAgain, why));
        }
        Err(e) if e.kind() == Some(StmtKind::Unique) => {
            let Some((earlier_key, sigs)) = earlier_issue(svc, checkout, &request).await? else {
                return Err(refused(IssueRefusal::TryAgain, "try the request again"));
            };
            let public = held_public(svc, &earlier_key);
            return Ok(issue_answer(
                &tier,
                &earlier_key,
                public,
                sigs,
                schedule(issued + n),
            ));
        }
        Err(e) => return Err(db_err(e)),
    }
    Ok(issue_answer(
        &tier,
        &key_id,
        Some(public),
        sigs,
        schedule(issued + n),
    ))
}

/// What identifies an issue request: its checkout, its key and its blinded messages in order.
fn issue_request_hash(checkout: &str, key_id: &str, blinded: &[String]) -> String {
    let what = format!("{checkout}\n{key_id}\n{}", blinded.join(","));
    azlin_proto::hex(&azlin_proto::sha256(what.as_bytes()))
}

/// The answer an earlier identical request got: its key and signatures.
async fn earlier_issue<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    request: &str,
) -> Result<Option<(String, Vec<String>)>, Response> {
    let sql =
        "select key_id, signatures from token_issues where checkout_id = ? and request_hash = ?";
    // asked after the issue's own insert met a row of the table: it is there. A database
    // without it is behind the code (REVIEW28 X-AR3-N6), not a request nobody answered
    let rows = svc
        .dbs
        .biz
        .query(sql, args![checkout, request])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| {
        let sigs = serde_json::from_str(&r.str("signatures")).unwrap_or_default();
        (r.str("key_id"), sigs)
    }))
}

/// The public key of an issuer this server holds now (none: it makes or loads it on first use).
fn held_public<H: HttpPost>(svc: &Service<H>, key_id: &str) -> Option<String> {
    let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    st.issuer_keys.get(key_id).and_then(|i| i.public_pem().ok())
}

fn already_issued(issued: i64, months: i64) -> Response {
    let why = format!("{issued} of {months} tokens already issued");
    refused(IssueRefusal::AlreadyIssued, why)
}

fn issue_answer(
    tier: &str,
    key_id: &str,
    public: Option<String>,
    sigs: Vec<String>,
    schedule: IssueSchedule,
) -> Response {
    let answer = IssueAnswer {
        tier: tier.to_string(),
        key_id: key_id.to_string(),
        public_key_pem: public,
        blind_signatures: sigs,
        schedule,
    };
    Response::answer(200, &answer)
}

/// How long the answers of `/v1/tokens/issue` are kept: as long as the tokens they sign can be
/// redeemed. An app whose answer was lost asks again whenever it next runs - after a month
/// away too - and the signatures name no token (they are blind).
pub const ISSUES_KEPT_DAYS: azlin_proto::units::Days =
    azlin_proto::units::Days::new(TOKEN_VALID_YEARS as u32 * 366);

/// The answers of `/v1/tokens/issue` past [`ISSUES_KEPT_DAYS`] (tick).
pub async fn purge_issues<H: HttpPost>(svc: &Service<H>, now: i64) {
    let sql = "delete from token_issues where day < ?";
    let before = now.div_euclid(86_400) - ISSUES_KEPT_DAYS.to_i64();
    match svc.dbs.biz.execute(sql, args![before]).await {
        Ok(_) => {}
        // what only grows, swept: a database without the table has nothing to sweep (the schema
        // gap itself is the tick's to say)
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => {}
        Err(e) => crate::log_err(&format!("token issues: {e}")),
    }
}

/// The token message a client signs: `azlin-period-v1:<tier>:<year>:<32 random bytes hex>`.
pub fn token_message(tier: &str, year: i64, nonce_hex: &str) -> Vec<u8> {
    format!("azlin-period-v1:{tier}:{year}:{nonce_hex}").into_bytes()
}

/// The name of a token in `period_tokens`: the hash of its message.
pub(crate) fn spent_name(tier: &str, year: i64, nonce_hex: &str) -> String {
    blake3::hash(&token_message(tier, year, nonce_hex))
        .to_hex()
        .to_string()
}

/// A period token as somebody shows it: nothing of it is checked yet.
pub(crate) struct ShownToken {
    pub tier: String,
    year: i64,
    nonce: String,
    signature: Vec<u8>,
    randomizer: Option<MessageRandomizer>,
}

impl ShownToken {
    /// The token in the fields `tier`, `year`, `nonce`, `signature` and `randomizer` of `body`.
    ///
    /// # Errors
    ///
    /// 400 `bad_request` for a signature that is no base64.
    pub(crate) fn of(body: &serde_json::Value) -> Result<ShownToken, Response> {
        let text = |name: &str| body.get(name).and_then(serde_json::Value::as_str);
        Ok(ShownToken {
            tier: text("tier").unwrap_or("").to_string(),
            year: body.get("year").and_then(|y| y.as_i64()).unwrap_or(0),
            nonce: text("nonce").unwrap_or("").to_string(),
            signature: text("signature")
                .and_then(azlin_proto::b64_decode)
                .ok_or_else(|| Response::error(400, "bad_request", "signature"))?,
            randomizer: text("randomizer")
                .and_then(azlin_proto::b64_decode)
                .and_then(|v| <[u8; 32]>::try_from(v).ok())
                .map(MessageRandomizer),
        })
    }

    /// Checks that an issuer key of this server signed it, and answers with the hash of its message, by which it is
    /// spent once.
    ///
    /// # Errors
    ///
    /// `token_expired`, `unknown_issuer`, `bad_token`; 500 for an issuer key whose row no server of ours wrote.
    pub(crate) async fn check<H: HttpPost>(
        &self,
        svc: &Service<H>,
        now: i64,
    ) -> Result<String, Response> {
        let (tier, year) = (&self.tier, self.year);
        // the issuing year, or the clock's when a Worker still issues with last year's keys (F31)
        let cfg_year = svc
            .config()
            .issuer_year(now)
            .max(azlin_proto::time::parts(now).0);
        if year < cfg_year - TOKEN_VALID_YEARS || year > cfg_year {
            return Err(Response::error(
                400,
                "token_expired",
                "the token's issuer year is not valid",
            ));
        }
        let pk_pem = match held_public(svc, &format!("{tier}/{year}")) {
            Some(p) => p,
            None => {
                let r = svc
                    .dbs
                    .accounts
                    .query(
                        "select pubkey_pem, mac from issuer_keys where tier = ? and year = ?",
                        args![tier.clone(), year],
                    )
                    .await
                    .map_err(db_err)?;
                let row = r.first().ok_or_else(|| {
                    Response::error(
                        400,
                        "unknown_issuer",
                        "no issuer key for that tier and year",
                    )
                })?;
                let pem = row.str("pubkey_pem");
                let msg = money_seal::issuer_msg(tier, year, &pem);
                let kept = row.opt_str("mac");
                money_seal::check(
                    svc,
                    "a period token's issuer key",
                    &msg,
                    kept.as_deref(),
                    UnixSecs::new(now),
                )
                .await?;
                pem
            }
        };
        let pk =
            Pk::from_pem(&pk_pem).map_err(|e| Response::error(500, "internal", e.to_string()))?;
        let msg = token_message(tier, year, &self.nonce);
        pk.verify(&Signature(self.signature.clone()), self.randomizer, &msg)
            .map_err(|_| {
                Response::error(400, "bad_token", "the token signature does not verify")
            })?;
        Ok(spent_name(tier, year, &self.nonce))
    }
}

/// `POST /v1/drives/{id}/redeem {"tier", "year", "nonce", "signature", "randomizer"?}`: extends the period
/// by one month. Only the nonce hash is stored, with the tier and the drive; the same token again from
/// that drive answers 200 again, from any other 409 `token_used`. A banned drive is refused first.
pub async fn redeem<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    // a banned drive cannot use the month, so it does not spend the token on it
    crate::ban::not_banned(&drive)?;
    // a locked drive comes back only to its owner: the proof first, the token kept until then
    crate::archive::may_pay(svc, &drive).await?;
    let locked = crate::archive::is_locked(&drive.status);
    let body = req.json();
    let shown = ShownToken::of(&body)?;
    let tier = shown.tier.clone();
    // a token of another tier changes the drive's tier when asked to (decision 5), else buys
    // its worth in the drive's tier; a tier the server cannot size is none
    let other_tier = tier != drive.tier;
    if other_tier && locked {
        return Err(redeem_refused(
            RedeemRefusal::WrongTier,
            "a locked drive comes back in its own tier; change the tier once it is back",
        ));
    }
    if other_tier && (tiers::quota_of(&tier).is_none() || tiers::quota_of(&drive.tier).is_none()) {
        return Err(redeem_refused(
            RedeemRefusal::WrongTier,
            "the token is for another tier",
        ));
    }
    let nonce_hash = shown.check(svc, now).await?;
    let spend = Spend::Token(&nonce_hash);
    if !spend.begin(svc).await? {
        // it gave its month before: to this drive, whose retry gets its answer again below, or the note beside
        // the drives was taken away
        let sql = "select drive from period_tokens where nonce_hash = ?";
        let rows = svc
            .dbs
            .accounts
            .query(sql, args![nonce_hash.clone()])
            .await
            .map_err(db_err)?;
        if rows.is_empty() {
            crate::log_err("a period token that gave its month has no note in accounts any more");
            let why = "this token was already redeemed";
            return Err(Response::error(409, "token_used", why));
        }
    }
    if other_tier {
        let answer = redeem_other_tier(svc, id, &drive, &tier, &nonce_hash, &body, now).await?;
        spend.finish(svc).await;
        return Ok(answer);
    }
    // The spend and the month are one transaction: a failure in between keeps the token. The
    // drive's row is MAC'd (WO-1): the month is added to the row as it was read and written with a
    // compare-and-set on its version, in the same transaction as the spend - two tokens redeemed at
    // once are two months (the second reads the row again), and the token is kept when the row
    // moved. From a day's start (D37): a lapsed drive's new period says nothing finer. A locked
    // drive's month counts from its old period end (archive::add_period).
    let tomorrow = azlin_proto::time::day_start(now) + 86_400;
    let mut until = None;
    for _ in 0..azlin_proto::rowsig::CAS_TRIES {
        let Some(read) = drives::entitlement::read(svc, id, drives::entitlement::day(now)).await?
        else {
            return Err(Response::error(404, "no_such_drive", "unknown drive"));
        };
        let master = svc.current_master().await?;
        let (after, step) = read.row.step(&master, |f| {
            crate::archive::add_period(f, tomorrow, azlin_proto::units::Days::new(30).secs())
        });
        let mut tx = Tx::new();
        tx.push(Stmt::new(
            "insert into period_tokens(nonce_hash, tier, drive) values(?, ?, ?)",
            args![nonce_hash.clone(), tier.clone(), id],
        ));
        tx.cas(step, drives::entitlement::MOVED);
        if lapsed(&read.row.fields, tomorrow) {
            tx.push(crate::ending::began(id, drives::entitlement::day(tomorrow)));
        }
        match svc.dbs.accounts.commit(&tx).await {
            Ok(_) => {
                until = after.period_until.map(|t| t.get());
                break;
            }
            // the drive moved after the read (a refresh, the tick, a payment): read again, the
            // token is not spent
            Err(TxError::Refused(why)) if why == drives::entitlement::MOVED => continue,
            Err(e @ TxError::Refused(_)) => return Err(crate::tx_err(e)),
            Err(TxError::Failed(e)) => {
                // Rolled back. A nonce row now means the token was spent before this request: by
                // this drive, the answer it got then (a lost answer retried); by another, refused.
                let earlier = svc
                    .dbs
                    .accounts
                    .query(
                        "select drive from period_tokens where nonce_hash = ?",
                        args![nonce_hash.clone()],
                    )
                    .await
                    .map_err(db_err)?;
                let Some(row) = earlier.first() else {
                    return Err(db_err(e));
                };
                if row.str("drive") != id {
                    return Err(Response::error(
                        409,
                        "token_used",
                        "this token was already redeemed",
                    ));
                }
                until = drives::load_drive(svc, id).await?.period_until;
                break;
            }
        }
    }
    if until.is_some() {
        spend.finish(svc).await;
    }
    let Some(until) = until else {
        // the row kept moving under the redemption (nothing was spent), or has no period
        return Err(Response::error(
            503,
            "try_again",
            "the drive changed meanwhile; try again",
        ));
    };
    if locked {
        // a locked drive stays locked until it is proven and paid through the day it was
        // locked; then it comes back (at once when its files never left the servers). A retry
        // runs this again, so a failure here heals with it.
        let archive = crate::archive::restore_due(svc, id, now).await?;
        let until = match &archive {
            Some(_) => until,
            None => drives::load_drive(svc, id)
                .await?
                .period_until
                .unwrap_or(until),
        };
        let answer = RedeemAnswer {
            period_until: Rfc3339::from_unix(until),
            tier: None,
            credited_days: None,
            archive,
        };
        return Ok(Response::answer(200, &answer));
    }
    // paid: the unpaid hold lifted, and only it - a recovery-key lockdown pending (D42) or an
    // operator's freeze holds on (K1-1, K2-23). A retry runs this again, so a failure here heals
    // with it.
    drives::change_bucket(svc, &drive.bucket, UnixSecs::new(now), |_, holds| {
        holds.lift(azlin_proto::control::ReadOnlyWhy::Unpaid)
    })
    .await?;
    Ok(Response::json(
        200,
        json!({"period_until": azlin_proto::time::rfc3339(until)}),
    ))
}

/// A redemption refused as the contract words it, at its status, with a sentence for logs.
pub(crate) fn redeem_refused(refusal: RedeemRefusal, why: impl Into<String>) -> Response {
    let mut v =
        serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
    v["message"] = json!(why.into());
    Response::json(refusal.status(), v)
}

/// What [`redeem_other_tier`] does to the drive's row (WO-1): the change, and the guards its
/// statements had in their WHERE, now checked on the row as read.
enum Plan {
    /// A bigger tier at once, the period made from the remaining days credited at their worth in it.
    Upgrade { until: i64 },
    /// A smaller tier, a month after the paid period.
    Smaller { secs: i64 },
    /// The token's worth in the drive's own tier.
    Month { secs: i64 },
}

impl Plan {
    /// Whether the plan applies to the row as read: not locked, and for a tier change still the
    /// tier it was made from (an upgrade also the period it was made from).
    fn fits(&self, f: &azlin_proto::rowsig::DriveFields, tier: &str, until_now: i64) -> bool {
        if crate::archive::is_locked(&f.status) {
            return false;
        }
        match self {
            Plan::Upgrade { .. } => {
                f.tier == tier && f.period_until.map_or(0, |p| p.get()) == until_now
            }
            Plan::Smaller { .. } => f.tier == tier,
            Plan::Month { .. } => true,
        }
    }

    /// The row after the plan: the statements' SETs.
    fn apply(
        &self,
        f: &mut azlin_proto::rowsig::DriveFields,
        tier: &str,
        quota_new: i64,
        tomorrow: i64,
    ) {
        let current = f.period_until.map_or(0, |p| p.get());
        let until = match self {
            Plan::Upgrade { until } => *until,
            Plan::Smaller { secs } | Plan::Month { secs } => {
                current.max(tomorrow).saturating_add(*secs)
            }
        };
        if matches!(self, Plan::Upgrade { .. } | Plan::Smaller { .. }) {
            f.tier = tier.to_string();
            f.quota_bytes = drives::entitlement::quota(quota_new);
        }
        f.period_until = Some(drives::entitlement::day(until));
        f.status = "active".into();
    }
}

/// Whether a drive has no time left on the day before `tomorrow`: a month put on it begins then. A locked one pays its old
/// time first.
fn lapsed(f: &azlin_proto::rowsig::DriveFields, tomorrow: i64) -> bool {
    !crate::archive::is_locked(&f.status) && f.period_until.map_or(0, |p| p.get()) < tomorrow
}

/// What a month of `a` and of `b` are worth against each other: their monthly prices in the
/// active ladder's currency, else (no ladder, a tier it does not price) their sizes.
pub(crate) async fn worths<H: HttpPost>(
    svc: &Service<H>,
    a: &str,
    b: &str,
    now: i64,
) -> (i64, i64) {
    let view = tiers::view(svc, now).await;
    let priced = view.active(now).and_then(|l| {
        let worth = |t: &str| {
            l.tier(t)
                .and_then(|lt| tiers::cents_per_month(lt, &l.currency))
        };
        Some((worth(a)?, worth(b)?))
    });
    let sized = || {
        let quota = |t: &str| tiers::quota_of(t).map_or(1, |(_, q)| q.max(1));
        (quota(a), quota(b))
    };
    priced
        .filter(|(x, y)| *x > 0 && *y > 0)
        .unwrap_or_else(sized)
}

/// `secs` scaled by `num / den`, never past i64 (a period's seconds times a price or a size).
pub(crate) fn scaled(secs: i64, num: i64, den: i64) -> i64 {
    let v = i128::from(secs.max(0)) * i128::from(num) / i128::from(den.max(1));
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// What the drive's bucket holds as a node of its block counted and signed it (HeadBucket's
/// `x-azlin-usage-proof`, which the app passes on as `usage_proof`), fresh; `None` without such
/// a statement. The app's own figure decides nothing: under-reported, it would let a drive keep
/// more data than the smaller tier it pays for.
async fn node_count<H: HttpPost>(
    svc: &Service<H>,
    drive: &drives::Drive,
    body: &serde_json::Value,
    now: i64,
) -> Result<Option<azlin_proto::usage::UsageProof>, Response> {
    use azlin_proto::usage::UsageProof;
    let Some(header) = body.get("usage_proof").and_then(|p| p.as_str()) else {
        return Ok(None);
    };
    let signers = svc.signers(now).await?;
    let nodes = drives::signed_nodes(svc, drive.block_id, &signers).await?;
    let key_of = |id: i64| {
        nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.sign_pubkey.clone())
    };
    Ok(UsageProof::verify(header, &drive.bucket, now, key_of).ok())
}

/// [`redeem`] of a token of another tier than the drive's (`tier`). With `"change_tier": true`
/// it moves the drive to that tier (decision 5): a bigger one at once, the remaining days
/// credited at their worth in it, from tomorrow plus the token's month; a smaller one only from
/// [`CHANGE_AHEAD_SECS`] before the period ends and only when the drive's bytes fit as a node
/// counted them ([`node_count`]),
/// the month after the paid period. Without it the month buys its worth in the drive's tier
/// (a month left from before a change). Refused before anything is spent; the spend, the drive
/// row and the bucket's quota follow as in a month's redemption.
async fn redeem_other_tier<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    drive: &drives::Drive,
    tier: &str,
    nonce_hash: &str,
    body: &serde_json::Value,
    now: i64,
) -> ApiResult {
    const MONTH: i64 = 2_592_000;
    let tomorrow = azlin_proto::time::day_start(now) + 86_400;
    let until_now = drive.period_until.unwrap_or(0);
    let (_, quota_new) = tiers::quota_of(tier).unwrap_or_default();
    let (_, quota_old) = tiers::quota_of(&drive.tier).unwrap_or_default();
    let change = body
        .get("change_tier")
        .and_then(|c| c.as_bool())
        .unwrap_or(false);
    let mut size = None;
    let (plan, credited_days) = if change && quota_new > quota_old {
        let (old, new) = worths(svc, &drive.tier, tier, now).await;
        size = Some((old, new));
        let credited = scaled(until_now - tomorrow, old, new);
        let until = tomorrow + credited + MONTH;
        let days = u32::try_from(credited / 86_400).unwrap_or(u32::MAX);
        (Plan::Upgrade { until }, Some(days))
    } else if change {
        if until_now - now > CHANGE_AHEAD_SECS {
            let from = Rfc3339::from_unix(until_now - CHANGE_AHEAD_SECS);
            let why = "a smaller tier is taken at the end of the paid period";
            return Err(redeem_refused(RedeemRefusal::ChangeNotDue { from }, why));
        }
        let Some(proof) = node_count(svc, drive, body, now).await? else {
            let why =
                "a move to a smaller tier needs a node's fresh signed count of the drive's bytes";
            return Err(redeem_refused(RedeemRefusal::StoredBytesRequired, why));
        };
        let quota = u64::try_from(quota_new).unwrap_or(0);
        // as the node's write gate counts them at the new quota: the held bytes and the trash
        // and versions past it (ARCH27 K1-3: held alone let a drive move to a tier where every
        // write was refused until retention purged). A statement of a node from before the
        // retained bytes names none: its held bytes decide, as before.
        let stored = proof.counted_against(quota);
        if stored > quota {
            let refusal = RedeemRefusal::DoesNotFit {
                stored: StoredBytes(stored),
                quota: StoredBytes(quota),
            };
            return Err(redeem_refused(
                refusal,
                "free space before the smaller tier",
            ));
        }
        (Plan::Smaller { secs: MONTH }, None)
    } else {
        let (token, own) = worths(svc, tier, &drive.tier, now).await;
        let secs = scaled(MONTH, token, own).max(86_400);
        (Plan::Month { secs }, None)
    };
    // The drive's row is MAC'd (WO-1): the change is made here from the row as it is read and
    // written with a compare-and-set on its version; the token is recorded only when it applied
    // (`changes() = 1`), in the same transaction. A row that moved meanwhile (a refresh, the tick)
    // is read again; one that no longer fits the plan (the guards the statements had in their WHERE:
    // not locked, still the tier and the period the plan was made from) is a drive that changed.
    let mut settled = None;
    let mut last = None;
    for _ in 0..azlin_proto::rowsig::CAS_TRIES {
        let Some(read) = drives::entitlement::read(svc, id, drives::entitlement::day(now)).await?
        else {
            return Err(Response::error(404, "no_such_drive", "unknown drive"));
        };
        let master = svc.current_master().await?;
        let fits = plan.fits(&read.row.fields, &drive.tier, until_now);
        let planned = fits.then(|| {
            read.row.step(&master, |f| {
                plan.apply(f, tier, quota_new, tomorrow);
            })
        });
        let result = match &planned {
            Some((after, step)) => {
                let mut tx = Tx::new();
                tx.cas(step.clone(), drives::entitlement::MOVED)
                    .push(Stmt::new(
                        "insert into period_tokens(nonce_hash, tier, drive) values(?, ?, ?)",
                        args![nonce_hash, tier, id],
                    ));
                // what its time is made of (crate::ending)
                match (&plan, size) {
                    (Plan::Upgrade { .. }, Some((old, new))) => {
                        tx.extend(crate::ending::resized(
                            id,
                            drives::entitlement::day(tomorrow),
                            old,
                            new,
                        ));
                    }
                    (Plan::Month { .. }, _) => {
                        tx.push(crate::ending::given(
                            id,
                            after.period_until.unwrap_or_default(),
                        ));
                    }
                    _ => {}
                }
                if lapsed(&read.row.fields, tomorrow) {
                    tx.push(crate::ending::began(id, drives::entitlement::day(tomorrow)));
                }
                match svc.dbs.accounts.commit(&tx).await {
                    Ok(rows) => Ok(Some(rows)),
                    // the row moved after the read: nothing was written
                    Err(TxError::Refused(_)) => Ok(Some(Vec::new())),
                    Err(TxError::Failed(e)) => Err(e),
                }
            }
            None => Ok(None),
        };
        match (result, planned) {
            (Ok(Some(rows)), Some((after, _)))
                if rows.get(1).map_or(0, |r| r.affected_rows) == 1 =>
            {
                settled = Some((
                    after.period_until.map(|t| t.get()),
                    Some(after.tier.clone()),
                    i64::try_from(after.quota_bytes.get()).ok(),
                ));
                break;
            }
            // the row moved after the read: read again (nothing was written)
            (Ok(Some(_)), Some(_)) => continue,
            // the drive no longer fits, or the transaction failed
            (result, _) => {
                last = Some(result);
                break;
            }
        }
    }
    let after = match (settled, last) {
        (Some(done), _) => Some(done),
        // the drive changed meanwhile: its own lost answer asked again, or another change
        (None, last) => {
            let earlier = svc
                .dbs
                .accounts
                .query(
                    "select drive from period_tokens where nonce_hash = ?",
                    args![nonce_hash],
                )
                .await
                .map_err(db_err)?;
            match earlier.first().map(|r| r.str("drive") == id) {
                Some(true) => {}
                Some(false) => {
                    return Err(redeem_refused(
                        RedeemRefusal::TokenUsed,
                        "this token was already redeemed",
                    ))
                }
                None => {
                    if let Some(Err(e)) = last {
                        return Err(db_err(e));
                    }
                    return Err(redeem_refused(
                        RedeemRefusal::TryAgain,
                        "the drive changed meanwhile; try again",
                    ));
                }
            }
            let now_drive = drives::load_drive(svc, id).await?;
            Some((
                now_drive.period_until,
                Some(now_drive.tier),
                Some(now_drive.quota_bytes),
            ))
        }
    };
    let (until, now_tier, quota) = after.unwrap_or((None, None, None));
    let until = until.ok_or_else(|| Response::error(500, "internal", "the drive's period"))?;
    // paid: the unpaid hold lifted, and only it (a recovery-key lockdown pending, D42, or an
    // operator's freeze holds on: K1-1, K2-23), at the tier's quota; a retry runs this again, so
    // a failure here heals with it
    drives::change_bucket(svc, &drive.bucket, UnixSecs::new(now), |b, holds| {
        holds.lift(azlin_proto::control::ReadOnlyWhy::Unpaid);
        if let Some(q) = quota {
            b.quota_bytes = azlin_proto::units::ByteSize::from_i64(q).unwrap_or_default();
        }
    })
    .await?;
    let changed = now_tier.filter(|t| change && t == tier);
    let answer = RedeemAnswer {
        period_until: Rfc3339::from_unix(until),
        tier: changed,
        credited_days: credited_days.filter(|_| change),
        archive: None,
    };
    Ok(Response::answer(200, &answer))
}

/// The client side (AzDrive, tests): blind a fresh token message for `tier`/`year`.
pub struct ClientToken {
    pub nonce_hex: String,
    pub blinding: BlindingResult,
}

pub fn client_blind(pk_pem: &str, tier: &str, year: i64) -> Result<(ClientToken, String), String> {
    let pk = Pk::from_pem(pk_pem).map_err(|e| e.to_string())?;
    let nonce_hex = azlin_proto::hex(&azlin_proto::random_vec(32));
    let msg = token_message(tier, year, &nonce_hex);
    let blinding = pk.blind(&mut DefaultRng, &msg).map_err(|e| e.to_string())?;
    let blinded_b64 = azlin_proto::b64(&blinding.blind_message);
    Ok((
        ClientToken {
            nonce_hex,
            blinding,
        },
        blinded_b64,
    ))
}

/// The client side: unblind a signature into the `(signature, randomizer)` pair to redeem.
pub fn client_finalize(
    pk_pem: &str,
    tier: &str,
    year: i64,
    tok: &ClientToken,
    blind_sig_b64: &str,
) -> Result<(String, Option<String>), String> {
    let pk = Pk::from_pem(pk_pem).map_err(|e| e.to_string())?;
    let blind_sig = BlindSignature(azlin_proto::b64_decode(blind_sig_b64).ok_or("base64")?);
    let msg = token_message(tier, year, &tok.nonce_hex);
    let sig = pk
        .finalize(&blind_sig, &tok.blinding, &msg)
        .map_err(|e| e.to_string())?;
    Ok((
        azlin_proto::b64(&sig.0),
        tok.blinding.msg_randomizer.map(|r| azlin_proto::b64(&r.0)),
    ))
}

#[cfg(test)]
#[path = "tests/redeem_tests.rs"]
mod redeem_tests;

#[cfg(test)]
#[path = "tests/instalment_tests.rs"]
mod instalment_tests;

#[cfg(test)]
#[path = "tests/tier_change_tests.rs"]
mod tier_change_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{post, ready, scripted, Row};

    const T: i64 = 1_791_255_600; // 2026-10-06

    /// An approved 3-month checkout `ck_1` with its issue key, and what the database answers.
    fn checkout(key_hash: &str) -> (&'static str, Vec<Row>) {
        let row: Row = vec![
            ("status", json!("approved")),
            ("tier", json!("100GB")),
            ("months", json!(3)),
            ("tokens_issued", json!(0)),
            ("mandate_ref", json!(null)),
            ("issue_key_hash", json!(key_hash)),
        ];
        ("from checkouts where id", vec![row])
    }

    fn issue(key: &str, key_id: Option<&str>) -> Request {
        let mut body = json!({"checkout_id": "ck_1", "issue_key": key, "blinded": ["AAAA"]});
        if let Some(k) = key_id {
            body["key_id"] = json!(k);
        }
        post("/v1/tokens/issue", &body.to_string())
    }

    fn counted(seen: &std::sync::Mutex<Vec<String>>) -> bool {
        let seen = seen.lock().unwrap();
        seen.iter().any(|s| s.contains("tokens_issued +"))
    }

    fn error_of(r: &Response) -> String {
        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
        v["error"].as_str().unwrap_or("").to_string()
    }

    /// An issuer key is private key material: it comes from `azctl token keys` (the Worker's
    /// secret, the native server's `--issuer-keys`), never from a request. A native server with a
    /// state directory answers a missing one the way the Worker does and writes nothing.
    /// WO-1: the plan of a tier change (or of a month in another tier's worth) applies only to the
    /// row it was made from - the guards the statements had in their WHERE, now checked on the row as
    /// read - and does what the statements' SETs did.
    #[test]
    fn wo_1_a_plan_applies_only_to_the_row_it_was_made_from() {
        use azlin_proto::rowsig::{DriveFields, RecoveryKeys};
        use azlin_proto::units::{ByteSize, UnixSecs};
        let row = |tier: &str, status: &str, until: i64| DriveFields {
            id: "d_x".into(),
            bucket: "d-x".into(),
            tier: tier.into(),
            quota_bytes: ByteSize::gib(1),
            status: status.into(),
            period_until: Some(UnixSecs::new(until)),
            recovery_keys: RecoveryKeys::NeverHad,
        };
        let up = Plan::Upgrade { until: 5_000 };
        assert!(up.fits(&row("100GB", "active", 5), "100GB", 5));
        assert!(
            !up.fits(&row("1TB", "active", 5), "100GB", 5),
            "its tier moved"
        );
        assert!(
            !up.fits(&row("100GB", "active", 6), "100GB", 5),
            "its period moved"
        );
        for locked in ["archived", "restore_pending"] {
            assert!(!up.fits(&row("100GB", locked, 5), "100GB", 5), "{locked}");
        }
        let down = Plan::Smaller { secs: 30 };
        assert!(
            down.fits(&row("1TB", "read_only", 6), "1TB", 5),
            "any period"
        );
        assert!(
            !down.fits(&row("50GB", "active", 5), "1TB", 5),
            "its tier moved"
        );
        assert!(!down.fits(&row("1TB", "archived", 5), "1TB", 5), "locked");
        let month = Plan::Month { secs: 100 };
        assert!(
            month.fits(&row("50GB", "read_only", 1), "1TB", 5),
            "any tier"
        );
        assert!(
            !month.fits(&row("1TB", "restore_pending", 1), "1TB", 5),
            "locked"
        );
        // what the statements set
        let done = |f: &DriveFields| {
            (
                f.tier.clone(),
                f.status.clone(),
                f.period_until.map(|p| p.get()),
                f.quota_bytes.get(),
            )
        };
        let mut f = row("100GB", "read_only", 50);
        up.apply(&mut f, "1TB", 1_000, 20);
        assert_eq!(
            done(&f),
            ("1TB".into(), "active".into(), Some(5_000), 1_000)
        );
        // the paid period's end or tomorrow, whichever is later, then the month
        let mut f = row("1TB", "read_only", 50);
        down.apply(&mut f, "50GB", 500, 20);
        assert_eq!(done(&f), ("50GB".into(), "active".into(), Some(80), 500));
        let mut f = row("1TB", "active", 10);
        let before = f.quota_bytes.get();
        month.apply(&mut f, "100GB", 7, 20);
        assert_eq!(
            done(&f),
            ("1TB".into(), "active".into(), Some(120), before),
            "tomorrow is later than the period; the tier and the quota stay"
        );
    }

    #[test]
    fn a_native_server_makes_no_issuer_key_for_a_request() {
        let dir = std::env::temp_dir().join(format!(
            "azlin-token-issuer-{}",
            azlin_proto::hex(&azlin_proto::random_vec(8))
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::tests::service(false).config();
        cfg.state_dir = Some(dir.to_string_lossy().to_string());
        let svc = Service::new(
            azlin_proto::hrana::Client::new(crate::tests::NoDb, "http://127.0.0.1:1", None),
            cfg,
        );
        let r = issuer_for(&svc, "100GB", 2026).expect_err("no key made");
        assert_eq!(
            (r.status, error_of(&r).as_str()),
            (503, "issuer_key_missing")
        );
        assert!(svc.config().issuer_keys.is_empty());
        let written = std::fs::read_dir(&dir).unwrap().count();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(written, 0, "nothing written to the state directory");
    }

    #[test]
    fn a_token_issue_names_the_key_it_blinded_for_and_a_changed_key_signs_nothing() {
        let (key, hash) = crate::payments::new_issue_key();
        let (svc, seen) = scripted(vec![checkout(&hash)]);
        let r = ready(svc.handle(issue(&key, None), T));
        assert_eq!((r.status, error_of(&r).as_str()), (400, "key_id_required"));
        // the client fetched 2025's key, the year turned, the server holds only 2026's
        let r = ready(svc.handle(issue(&key, Some("100GB/2025")), T));
        let answer = String::from_utf8_lossy(&r.body).to_string();
        let got = (r.status, error_of(&r));
        assert_eq!(got, (409, "key_changed".to_string()), "{answer}");
        assert!(answer.contains("100GB/2026"), "names the key now: {answer}");
        assert!(!counted(&seen), "nothing is counted as issued");
    }
}
