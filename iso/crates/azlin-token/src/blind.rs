//! Blind-signed period tokens (D37, §18.2; RFC 9474 via `blind-rsa-signatures`): one issuer key per tier
//! and year; a paid checkout gets up to `months` blind signatures at once, in good faith. The app gives a token to an
//! account of a storage ([`crate::paid`]), which has a month for it, and nobody learns who paid. No timestamps anywhere
//! (nonce hashes only).

use azlin_contract::{IssueAnswer, IssueRefusal, IssueSchedule, RedeemRefusal};
use azlin_proto::args;
use azlin_proto::hrana::{HttpPost, Stmt, StmtKind};
use azlin_proto::units::UnixSecs;
use blind_rsa_signatures::{
    BlindSignature, BlindingResult, DefaultRng, KeyPair, MessageRandomizer, PublicKey, Randomized,
    SecretKey, Sha384, Signature, PSS,
};
use serde_json::json;

use crate::money_seal::Sale;
use crate::{db_err, money_seal, tiers, ApiResult, Request, Response, Service};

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

/// A redemption refused as the contract words it, at its status, with a sentence for logs.
pub(crate) fn redeem_refused(refusal: RedeemRefusal, why: impl Into<String>) -> Response {
    let mut v =
        serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
    v["message"] = json!(why.into());
    Response::json(refusal.status(), v)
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

/// `time` scaled by `num / den`, never past i64 (the days of a period times a price or a size).
pub(crate) fn scaled(secs: i64, num: i64, den: i64) -> i64 {
    let v = i128::from(secs.max(0)) * i128::from(num) / i128::from(den.max(1));
    i64::try_from(v).unwrap_or(i64::MAX)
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
#[path = "tests/instalment_tests.rs"]
mod instalment_tests;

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
