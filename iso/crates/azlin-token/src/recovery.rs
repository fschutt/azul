//! A drive's recovery keys (§18.7, D51): Ed25519 keys whose private halves only the owner can
//! derive (the emergency kit's code, a passkey's PRF output). Any one of them locks the drive down
//! with the 48 h notice (D42). The server keeps the public halves only, each MAC'd by a token
//! master (AZLINSEC17 F25): a key a database writer planted locks nothing down.
//!
//! A key from before several keys lives in `drives.recovery_pubkey` (its MAC `recovery_mac`) and
//! is listed as [`LEGACY_KEY_ID`]; every key registered since is a `recovery_keys` row.

use azlin_contract::IdempotentScope;
use azlin_proto::hrana::{Check, HttpPost, Row, Stmt, Tx, Value};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::RecoveryKeys;
use azlin_proto::{args, keys, rowsig};
use serde_json::{json, Value as J};

use crate::drives::{self, Drive};
use crate::idempotent::{Committed, Guard, Kept, Once};
use crate::{db_err, ApiResult, Request, Response, Service};

/// The id a key from before several keys (`drives.recovery_pubkey`) is listed under.
pub const LEGACY_KEY_ID: &str = "rk_legacy";
/// The label of a key from before, and of one `POST /v1/drives/{id}/recovery` gets without one.
pub const KIT_LABEL: &str = "recovery code";
/// A drive's recovery keys at most (the kit, passkeys, an organisation's).
pub const MAX_KEYS: usize = 10;
/// A label's longest, in characters.
pub const LABEL_MAX_CHARS: usize = 64;

/// One recovery key of a drive.
#[derive(Debug, Clone)]
pub struct RecoveryKey {
    pub id: String,
    pub drive: String,
    /// Ed25519, standard base64 with padding.
    pub pubkey: String,
    pub label: String,
    /// A day start (D37); none for a key from before.
    pub created_at: Option<i64>,
    pub mac: Option<String>,
    /// A key from before (`drives.recovery_pubkey`), not a `recovery_keys` row.
    pub legacy: bool,
}

impl RecoveryKey {
    /// What its MAC covers: [`rowsig::recovery_msg`] for a key from before, else
    /// [`rowsig::recovery_key_msg`].
    fn msg(&self) -> Vec<u8> {
        if self.legacy {
            rowsig::recovery_msg(&self.drive, Some(self.pubkey.as_str()))
        } else {
            rowsig::recovery_key_msg(&self.id, &self.drive, &self.pubkey, &self.label)
        }
    }

    /// Whether a master this server holds MAC'd it.
    pub(crate) fn verified(&self, held: &[MasterKey]) -> bool {
        rowsig::mac_ok(held, &self.msg(), self.mac.as_deref())
    }

    /// As the owner sees it (never the MAC).
    fn json(&self, held: &[MasterKey]) -> J {
        json!({
            "key_id": self.id,
            "label": self.label,
            "recovery_pubkey": self.pubkey,
            "created_at": self.created_at.map(azlin_proto::time::rfc3339),
            "verified": self.verified(held),
        })
    }
}

fn row_key(r: &Row<'_>) -> RecoveryKey {
    RecoveryKey {
        id: r.str("id"),
        drive: r.str("drive"),
        pubkey: r.str("pubkey"),
        label: r.str("label"),
        created_at: r.opt_i64("created_at"),
        mac: r.opt_str("mac"),
        legacy: false,
    }
}

/// The `recovery_keys` rows `sql` selects. A database without the table is behind the code
/// (503), not a database without keys: a lockdown would be refused as "no recovery key", the
/// owner's list would be empty (REVIEW28 X-AR3-N6).
async fn table_keys<H: HttpPost>(
    svc: &Service<H>,
    sql: &str,
    args: Vec<Value>,
) -> Result<Vec<RecoveryKey>, Response> {
    let rows = svc.dbs.accounts.query(sql, args).await.map_err(db_err)?;
    Ok(rows.iter().map(|r| row_key(&r)).collect())
}

/// Every recovery key of `drive`: the one from before first (if any), then the others by id. An
/// error when it has none and its own row says that it had one: the last key cannot be removed, so
/// somebody deleted the rows, and a drive without a key would take the next one on the token of a
/// device alone.
pub async fn keys_of<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
) -> Result<Vec<RecoveryKey>, Response> {
    let mut out = Vec::new();
    if let Some(pk) = &drive.recovery_pubkey {
        out.push(RecoveryKey {
            id: LEGACY_KEY_ID.to_string(),
            drive: drive.id.clone(),
            pubkey: pk.clone(),
            label: KIT_LABEL.to_string(),
            created_at: None,
            mac: drive.recovery_mac.clone(),
            legacy: true,
        });
    }
    let sql = "select * from recovery_keys where drive = ? order by id";
    out.extend(table_keys(svc, sql, args![drive.id.as_str()]).await?);
    match (drive.recovery_keys, out.is_empty()) {
        (RecoveryKeys::HasHad, true) => {
            crate::log_err(&format!(
                "drive {}: it had a recovery key and the database has none of it any more; refused",
                drive.id
            ));
            let why = "the drive's record is inconsistent";
            Err(Response::error(500, "internal", why))
        }
        (RecoveryKeys::HasHad, false) | (RecoveryKeys::NeverHad, _) => Ok(out),
    }
}

/// The write that notes in the drive's own row that it has a recovery key now, for the transaction
/// that stores the key; none when the row says so already. It applies only while the drive is as it
/// was read, so of two first keys at once one is refused.
fn has_one_now(master: &MasterKey, drive: &Drive) -> Option<Stmt> {
    match drive.recovery_keys {
        RecoveryKeys::HasHad => None,
        RecoveryKeys::NeverHad => {
            let (_, step) = drive
                .row()
                .step(master, |f| f.recovery_keys = RecoveryKeys::HasHad);
            Some(step)
        }
    }
}

/// The key of a request body: `recovery_pubkey`, an Ed25519 public key in base64, as standard
/// base64 with padding (the form the lookup compares).
pub(crate) fn pubkey_of(body: &J) -> Result<String, Response> {
    let pk = body
        .get("recovery_pubkey")
        .and_then(|p| p.as_str())
        .ok_or_else(|| {
            Response::error(
                400,
                "bad_request",
                "recovery_pubkey (Ed25519, base64) required",
            )
        })?;
    canonical(pk).ok_or_else(|| Response::error(400, "bad_request", "not an Ed25519 public key"))
}

/// An Ed25519 public key `pk` as standard base64 with padding (a key from before is stored as its
/// client sent it); none when it is not one.
fn canonical(pk: &str) -> Option<String> {
    let vk = keys::ed::verifying_key_from_b64(pk).ok()?;
    Some(azlin_proto::b64(vk.as_bytes()))
}

/// The label of a request body: up to [`LABEL_MAX_CHARS`] characters without control characters,
/// trimmed; `default` when there is none.
pub(crate) fn label_of(body: &J, default: &str) -> Result<String, Response> {
    let label = body
        .get("label")
        .and_then(|l| l.as_str())
        .unwrap_or("")
        .trim();
    if label.chars().count() > LABEL_MAX_CHARS || label.chars().any(char::is_control) {
        let why = "label: up to 64 characters, no control characters";
        return Err(Response::error(400, "bad_request", why));
    }
    Ok(if label.is_empty() { default } else { label }.to_string())
}

/// A new key of `drive`, its id random (`rk_...`), dated by the day (D37).
fn new_key(drive: &str, pubkey: String, label: String, now: i64) -> RecoveryKey {
    RecoveryKey {
        id: azlin_proto::random_id("rk_"),
        drive: drive.to_string(),
        pubkey,
        label,
        created_at: Some(azlin_proto::time::day_start(now)),
        mac: None,
        legacy: false,
    }
}

/// The insert of `k`, MAC'd by `master`.
fn insert(master: &MasterKey, k: &RecoveryKey) -> Stmt {
    let mac = rowsig::row_mac(master, &k.msg());
    Stmt::new(
        "insert into recovery_keys(id, drive, pubkey, label, created_at, mac) values(?,?,?,?,?,?)",
        args![
            k.id.as_str(),
            k.drive.as_str(),
            k.pubkey.as_str(),
            k.label.as_str(),
            k.created_at,
            mac
        ],
    )
}

/// The statements that give a new drive `drive` its first recovery key (the dev signup's
/// `recovery_pubkey`, already [`pubkey_of`]'s form), MAC'd by `master`.
pub(crate) fn first_key(master: &MasterKey, drive: &str, pubkey: String, now: i64) -> [Stmt; 2] {
    let key = new_key(drive, pubkey, KIT_LABEL.to_string(), now);
    [
        Stmt::new(crate::schema_table("recovery_keys"), vec![]),
        insert(master, &key),
    ]
}

/// The drive and the member of a call that changes or lists the keys: the strict token check for
/// a change (`grant`), the read check for the list; never the pending family (D42).
async fn owner_call<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
    grant: bool,
) -> Result<(Drive, String), Response> {
    let drive = drives::load_drive(svc, id).await?;
    let (family, member) = if grant {
        drives::authenticate(svc, id, req, now).await?
    } else {
        drives::authenticate_read(svc, id, req, now).await?
    };
    drives::not_pending(&drive, &member)?;
    Ok((drive, family))
}

/// A call that changes the recovery keys: asked for the first time, or again after its answer
/// was lost.
enum Asked {
    First(Once),
    /// The first answer, again: it holds nothing secret and changes nothing, so it takes no
    /// signature anew.
    Again(Response),
}

/// The request `req` of the owner's family `family` that changes the recovery keys ([`Asked`]).
async fn recovery_once<H: HttpPost>(
    svc: &Service<H>,
    req: &Request,
    family: &str,
    now: i64,
) -> Result<Asked, Response> {
    let once = Once::of(
        req,
        IdempotentScope::RecoveryKey,
        &format!("family:{family}"),
    )?;
    Ok(match once.kept(svc, now).await? {
        Some(kept) => Asked::Again(kept_response(kept)),
        None => Asked::First(once),
    })
}

/// `GET /v1/drives/{id}/recovery_keys` (a read): `{"keys": [{"key_id", "label",
/// "recovery_pubkey", "created_at", "verified"}]}`.
pub async fn list<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let (drive, _) = owner_call(svc, id, req, now, false).await?;
    let held = svc.verifying_masters(now).await?;
    let have = keys_of(svc, &drive).await?;
    let listed: Vec<J> = have.iter().map(|k| k.json(&held)).collect();
    Ok(Response::json(200, json!({ "keys": listed })))
}

/// `POST /v1/drives/{id}/recovery_keys {"recovery_pubkey", "label", "nonce", "signature",
/// "key_id"?}` (a grant, and once the drive has a key a current key's signature over
/// `recovery-add:<drive>:<recovery_pubkey>:<nonce>`, F12): one more key, up to [`MAX_KEYS`]; 201
/// with the key as [`list`] shows it.
pub async fn add<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let (drive, family) = owner_call(svc, id, req, now, true).await?;
    let once = match recovery_once(svc, req, &family, now).await? {
        Asked::First(once) => once,
        Asked::Again(answer) => return Ok(answer),
    };
    let body = req.json();
    let pubkey = pubkey_of(&body)?;
    let label = label_of(&body, "")?;
    let have = keys_of(svc, &drive).await?;
    if have
        .iter()
        .any(|k| canonical(&k.pubkey).as_deref() == Some(pubkey.as_str()))
    {
        let why = "this key is a recovery key of the drive already";
        return Err(Response::error(409, "recovery_key_exists", why));
    }
    if have.len() >= MAX_KEYS {
        let why = "a drive has at most 10 recovery keys; remove one first";
        return Err(Response::error(409, "too_many_recovery_keys", why));
    }
    let what = format!("recovery-add:{}:{}", drive.id, given_key(&body));
    key_consent(svc, &drive, &have, &body, &what, now).await?;
    let master = svc.current_master().await?;
    let mut key = new_key(id, pubkey, label, now);
    // The checks above answer the common case; the insert repeats both, so two adds at once
    // cannot make an eleventh key or the same key twice (the way `remove` keeps the last one).
    let mac = rowsig::row_mac(&master, &key.msg());
    let guarded = Stmt::new(
        format!(
            "insert into recovery_keys(id, drive, pubkey, label, created_at, mac) \
             select ?,?,?,?,?,? \
             where (select count(*) from recovery_keys k where k.drive = ?) \
             + (select count(*) from drives where id = ? and recovery_pubkey is not null) \
             < {MAX_KEYS} \
             and not exists(select 1 from recovery_keys k where k.drive = ? and k.pubkey = ?)"
        ),
        args![
            key.id.as_str(),
            key.drive.as_str(),
            key.pubkey.as_str(),
            key.label.as_str(),
            key.created_at,
            mac.clone(),
            id,
            id,
            id,
            key.pubkey.as_str()
        ],
    );
    let mut stmts = Tx::new();
    stmts.push(Stmt::new(crate::schema_table("recovery_keys"), vec![]));
    if let Some(step) = has_one_now(&master, &drive) {
        stmts.cas(step, drives::entitlement::MOVED);
    }
    stmts.push(guarded);
    key.mac = Some(mac);
    let answer = key.json(&svc.verifying_masters(now).await?);
    let kept = Kept::Answer {
        status: 201,
        body: answer.clone(),
    };
    // the answer kept only with the key: an insert the guard refused keeps nothing
    let added = match once
        .commit(svc, stmts, Guard::Changed, vec![], &kept, now)
        .await?
    {
        Committed::Written(done) => done.last().map_or(0, |r| r.affected_rows) > 0,
        Committed::Repeat(kept) => return Ok(kept_response(kept)),
        Committed::GuardFailed => false,
    };
    if !added {
        // another add won meanwhile: whichever refusal holds now
        let have = keys_of(svc, &drive).await?;
        return Err(
            if have
                .iter()
                .any(|k| canonical(&k.pubkey).as_deref() == Some(key.pubkey.as_str()))
            {
                let why = "this key is a recovery key of the drive already";
                Response::error(409, "recovery_key_exists", why)
            } else if have.len() >= MAX_KEYS {
                let why = "a drive has at most 10 recovery keys; remove one first";
                Response::error(409, "too_many_recovery_keys", why)
            } else {
                Response::error(503, "try_again", drives::entitlement::MOVED)
            },
        );
    }
    Ok(Response::json(201, answer))
}

/// A kept answer of a recovery-key change, as sent the first time.
fn kept_response(kept: Kept) -> Response {
    match kept {
        Kept::Answer { status, body } | Kept::Request { status, body, .. } => {
            Response::json(status, body)
        }
        Kept::Family { .. } => {
            let why = "a recovery key's kept answer names a token family";
            Response::error(500, "internal", why)
        }
    }
}

/// `DELETE /v1/drives/{id}/recovery_keys/{key_id} {"nonce", "signature", "key_id"?}` (a grant,
/// and a current key's signature over `recovery-remove:<drive>:<key_id>:<nonce>`, F12): never the
/// drive's last key (409 `last_recovery_key`), so it keeps a way to lock it down without a device.
/// The delete itself is conditional on another key being left: two removals at once cannot take
/// both.
pub async fn remove<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    key_id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let (drive, family) = owner_call(svc, id, req, now, true).await?;
    let once = match recovery_once(svc, req, &family, now).await? {
        Asked::First(once) => once,
        Asked::Again(answer) => return Ok(answer),
    };
    let have = keys_of(svc, &drive).await?;
    let unknown = || Response::error(404, "no_such_key", "unknown recovery key");
    let last = || {
        let why = "the drive's last recovery key stays; add another first";
        Response::error(409, "last_recovery_key", why)
    };
    let Some(target) = have.iter().find(|k| k.id == key_id) else {
        return Err(unknown());
    };
    if have.len() <= 1 {
        return Err(last());
    }
    let what = format!("recovery-remove:{}:{key_id}", drive.id);
    key_consent(svc, &drive, &have, &req.json(), &what, now).await?;
    let remove = if target.legacy {
        let sql = "update drives set recovery_pubkey = null, recovery_mac = null where id = ? and recovery_pubkey is not null and exists(select 1 from recovery_keys k where k.drive = ?)";
        Stmt::new(sql, args![id, id])
    } else {
        let sql = "delete from recovery_keys where id = ? and drive = ? and ((select count(*) from recovery_keys k where k.drive = ?) > 1 or exists(select 1 from drives where id = ? and recovery_pubkey is not null))";
        Stmt::new(sql, args![key_id, id, id, id])
    };
    let answer = json!({ "removed": key_id });
    let kept = Kept::Answer {
        status: 200,
        body: answer.clone(),
    };
    // the answer kept only with the removal: one the guard refused keeps nothing
    let removed = match once
        .commit(svc, vec![remove], Guard::Changed, vec![], &kept, now)
        .await?
    {
        Committed::Written(done) => done.first().map_or(0, |r| r.affected_rows),
        Committed::Repeat(kept) => return Ok(kept_response(kept)),
        Committed::GuardFailed => 0,
    };
    if removed == 0 {
        // changed meanwhile: whichever answer holds now
        let drive = drives::load_drive(svc, id).await?;
        let have = keys_of(svc, &drive).await?;
        return Err(if have.iter().any(|k| k.id == key_id) {
            last()
        } else {
            unknown()
        });
    }
    Ok(Response::json(200, answer))
}

/// `POST /v1/drives/{id}/recovery {"recovery_pubkey", "label"?, "nonce", "signature",
/// "key_id"?}` (a grant, the route from before several keys; once the drive has a key, a current
/// key's signature over `recovery:<drive>:<recovery_pubkey>:<nonce>`, F12 option C): the drive's
/// only recovery key from now on - a new recovery code replaces the old one, which stops working
/// (§18.7 step 3). 200 `{"ok": true, "key_id", "label"}`.
pub async fn set_only<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let (drive, family) = owner_call(svc, id, req, now, true).await?;
    let once = match recovery_once(svc, req, &family, now).await? {
        Asked::First(once) => once,
        Asked::Again(answer) => return Ok(answer),
    };
    let body = req.json();
    let pubkey = pubkey_of(&body)?;
    let label = label_of(&body, KIT_LABEL)?;
    let have = keys_of(svc, &drive).await?;
    let what = format!("recovery:{}:{}", drive.id, given_key(&body));
    let consent = key_consent(svc, &drive, &have, &body, &what, now).await?;
    // the replacement holds only while what consented is as it was read (ARCH27 K2-24): the
    // consenting key still the drive's, or - with no key before - still none
    let guard = match &consent {
        // the key from before lives in the drive's row
        Some(k) if k.legacy => Guard::First(Check::Exists(
            "select 1 from drives where id = ? and recovery_pubkey = ?".into(),
            args![drive.id.as_str(), k.pubkey.as_str()],
        )),
        Some(k) => Guard::First(Check::Exists(
            "select 1 from recovery_keys where id = ? and drive = ?".into(),
            args![k.id.as_str(), drive.id.as_str()],
        )),
        None => Guard::First(Check::Absent(
            "select 1 from recovery_keys where drive = ?".into(),
            args![drive.id.as_str()],
        )),
    };
    let master = svc.current_master().await?;
    let key = new_key(&drive.id, pubkey, label, now);
    let only = "update drives set recovery_pubkey = null, recovery_mac = null where id = ?";
    let mut stmts = Tx::new();
    if let Some(step) = has_one_now(&master, &drive) {
        stmts.cas(step, drives::entitlement::MOVED);
    }
    stmts.extend([
        Stmt::new(crate::schema_table("recovery_keys"), vec![]),
        Stmt::new(
            "delete from recovery_keys where drive = ?",
            args![drive.id.as_str()],
        ),
        insert(&master, &key),
        Stmt::new(only, args![drive.id.as_str()]),
    ]);
    let answer = json!({"ok": true, "key_id": key.id, "label": key.label});
    let kept = Kept::Answer {
        status: 200,
        body: answer.clone(),
    };
    match once.commit(svc, stmts, guard, vec![], &kept, now).await? {
        Committed::Written(_) => Ok(Response::json(200, answer)),
        Committed::Repeat(kept) => Ok(kept_response(kept)),
        Committed::GuardFailed => {
            let why = "the drive's recovery keys changed meanwhile: sign again with a current key";
            Err(Response::error(503, "try_again", why))
        }
    }
}

/// The key a recovery-key lockdown request (`{"nonce", "signature", "key_id"?}`, the signature
/// over `lockdown:<drive>:<nonce>`) is signed by ([`find_signer`]).
pub async fn lockdown_signer<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    body: &J,
    now: i64,
) -> Result<RecoveryKey, Response> {
    find_signer(svc, drive, body, &format!("lockdown:{}", drive.id), now).await
}

/// The drive's key that signed `<what>:<nonce>` (`{"nonce", "signature", "key_id"?}` of `body`):
/// [`verify_signer`] of that message. The nonce is not counted here.
pub async fn find_signer<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    body: &J,
    what: &str,
    now: i64,
) -> Result<RecoveryKey, Response> {
    let nonce = body.get("nonce").and_then(|n| n.as_str()).unwrap_or("");
    let sig = body.get("signature").and_then(|n| n.as_str()).unwrap_or("");
    let wanted = body.get("key_id").and_then(|k| k.as_str());
    let msg = format!("{what}:{nonce}");
    verify_signer(svc, drive, msg.as_bytes(), sig, wanted, now).await
}

/// The drive's recovery key whose Ed25519 signature `sig` (standard base64) is over `msg`: any
/// of its keys, the one `wanted` names when given. 400 `no_recovery_key` without any, 401 when
/// none of them signed it; only a key a token master MAC'd for this drive counts (AZLINSEC17 F25:
/// 401 a wrong MAC, 503 none yet). Every signature by a drive's own key is checked here: a
/// lockdown, a change of its keys, a locked drive's proof (archive.rs).
pub async fn verify_signer<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    msg: &[u8],
    sig: &str,
    wanted: Option<&str>,
    now: i64,
) -> Result<RecoveryKey, Response> {
    let have = keys_of(svc, drive).await?;
    if have.is_empty() {
        let why = "no recovery key registered";
        return Err(Response::error(400, "no_recovery_key", why));
    }
    let signed = |k: &RecoveryKey| keys::ed::verify_b64(&k.pubkey, msg, sig).is_ok();
    let signer = have
        .into_iter()
        .filter(|k| wanted.is_none_or(|w| w == k.id))
        .find(signed)
        .ok_or_else(|| Response::error(401, "unauthorized", "bad recovery signature"))?;
    // MAC'd by a generation that is not retired (RCONTROL17 RC3)
    if !signer.verified(&svc.verifying_masters(now).await?) {
        return Err(drives::unverified("recovery key", signer.mac.is_none()));
    }
    Ok(signer)
}

/// What only the holder of a recovery key may do (F12, option 1 + C: the recovery code always
/// wins over a device): the key that signed `<what>:<nonce>`, its nonce counted once per drive
/// (as a lockdown's, AZLINSEC17 F14). 403 `recovery_key_required` without a signature.
pub async fn signed_by<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    body: &J,
    what: &str,
    now: i64,
) -> Result<RecoveryKey, Response> {
    if body.get("signature").is_none() {
        let why = "this takes a signature by one of the drive's recovery keys";
        return Err(Response::error(403, "recovery_key_required", why));
    }
    let signer = find_signer(svc, drive, body, what, now).await?;
    let nonce = body.get("nonce").and_then(|n| n.as_str()).unwrap_or("");
    drives::recovery_nonce_once(svc, &drive.id, nonce).await?;
    Ok(signer)
}

/// A change of the recovery keys of a drive that `have`s some (F12, option C): besides the drive
/// token, a current key's signature over `<what>:<nonce>` ([`signed_by`]). A drive that never had a
/// key takes its first on the token alone ([`keys_of`] refuses one whose keys are gone). Called
/// after every other check, so a request refused anyway spends no nonce.
async fn key_consent<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    have: &[RecoveryKey],
    body: &J,
    what: &str,
    now: i64,
) -> Result<Option<RecoveryKey>, Response> {
    if have.is_empty() {
        return Ok(None);
    }
    signed_by(svc, drive, body, what, now)
        .await
        .map(Some)
        .map_err(not_the_token)
}

/// The code of a recovery signature that is not one of the drive's keys (or whose key no master
/// verified), answered to a call a drive token already authenticated. Not yet in the contract's
/// table of codes (azlin-contract `AzlinError`): the app shows it as the refusal of that call.
pub const BAD_RECOVERY_SIGNATURE: &str = "bad_recovery_signature";

/// A 401 of the signature check, as 403 `bad_recovery_signature`: the call's drive token was
/// accepted, so it is the call that is refused. The app reads every 401 to a call that carries a
/// drive token as "the token is gone" and tells the user to sign in to the drive again, which a
/// mistyped recovery code does not need (REVIEW28 T1-7). The calls that no token vouched for
/// (the lockdown, its cancel, the lookup, a locked drive's proof) keep their 401.
fn not_the_token(r: Response) -> Response {
    if r.status != 401 {
        return r;
    }
    let message = serde_json::from_slice::<J>(&r.body)
        .ok()
        .and_then(|v| v["message"].as_str().map(String::from))
        .unwrap_or_else(|| "bad recovery signature".into());
    Response::error(403, BAD_RECOVERY_SIGNATURE, message)
}

/// The `recovery_pubkey` of a request as sent: what its signature covers.
fn given_key(body: &J) -> &str {
    body.get("recovery_pubkey")
        .and_then(|p| p.as_str())
        .unwrap_or("")
}

// ---- the lookup by recovery key (§18.8: the kit leaves the drive id out on purpose) ----------

/// How long a lookup challenge is good for.
pub const CHALLENGE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);

/// What a lookup challenge's MAC covers: its expiry and its random part (no table of that name:
/// no row's MAC is one).
fn challenge_msg(expires: i64, nonce: &str) -> Vec<u8> {
    rowsig::Msg::new("recovery_challenge")
        .int(expires)
        .text(nonce)
        .bytes()
}

/// `POST /v1/recovery/challenge`: a challenge for [`lookup`], `rc1.<expires>.<random>.<mac>`
/// (opaque to the client), good for [`CHALLENGE_SECS`]. Stateless: the MAC of a token master
/// this server holds makes it this server's; nothing is stored, the database is not asked.
pub fn challenge<H: HttpPost>(svc: &Service<H>, now: i64) -> ApiResult {
    let held = svc.config().masters();
    let master = crate::pick_master(&held, &[])
        .ok_or_else(|| Response::error(500, "internal", "no token master"))?;
    let expires = now + CHALLENGE_SECS.to_i64();
    let nonce = azlin_proto::b64url(&azlin_proto::random_vec(18));
    let mac = rowsig::row_mac(&master, &challenge_msg(expires, &nonce));
    Ok(Response::json(
        200,
        json!({
            "challenge": format!("rc1.{expires}.{nonce}.{mac}"),
            "expires_at": azlin_proto::time::rfc3339(expires),
        }),
    ))
}

/// Whether `c` is a [`challenge`] of this server still good at `now`.
fn challenge_ok(held: &[MasterKey], c: &str, now: i64) -> bool {
    let mut parts = c.splitn(4, '.');
    let (Some("rc1"), Some(expires), Some(nonce), Some(mac)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(expires) = expires.parse::<i64>() else {
        return false;
    };
    if expires <= now || expires > now + CHALLENGE_SECS.to_i64() {
        return false;
    }
    rowsig::mac_ok(held, &challenge_msg(expires, nonce), Some(mac))
}

/// `POST /v1/recovery/lookup {"recovery_pubkey", "challenge", "signature"}`: the drives the key
/// is a recovery key of, for a computer that never had them. The caller proves it holds the key:
/// an Ed25519 signature over `recovery-lookup:<challenge>`. The challenge and the signature are
/// checked before the database is asked, so without the key's private half a registered key and
/// a random one get the same 401 (`bad_challenge`, or `unauthorized` for the signature and a
/// malformed key alike); with it, 200 `{"drives": [{"drive_id", "key_id"}]}`, empty when the key
/// is nobody's. Only keys a token master MAC'd for their drive count (503 `not_verified` while
/// one is not MAC'd yet). The caller rate limits it per address.
pub async fn lookup<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    let body = req.json();
    let held = svc.config().masters();
    let c = body.get("challenge").and_then(|c| c.as_str()).unwrap_or("");
    if !challenge_ok(&held, c, now) {
        let why = "a challenge of POST /v1/recovery/challenge, at most 5 minutes old";
        return Err(Response::error(401, "bad_challenge", why));
    }
    let bad = || Response::error(401, "unauthorized", "bad recovery signature");
    let given = body
        .get("recovery_pubkey")
        .and_then(|p| p.as_str())
        .unwrap_or("");
    let pubkey = pubkey_of(&body).map_err(|_| bad())?;
    let sig = body.get("signature").and_then(|s| s.as_str()).unwrap_or("");
    let msg = format!("recovery-lookup:{c}");
    keys::ed::verify_b64(&pubkey, msg.as_bytes(), sig).map_err(|_| bad())?;
    // the key's holder: now the database (the keys of drives not deleted)
    let sql = "select k.id, k.drive, k.pubkey, k.label, k.mac from recovery_keys k join drives d on d.id = k.drive where k.pubkey = ? and d.deleted_at is null";
    let mut found = table_keys(svc, sql, args![pubkey.as_str()]).await?;
    // a key from before, stored as its client sent it
    let sql = "select id, recovery_pubkey, recovery_mac from drives where recovery_pubkey in (?, ?) and deleted_at is null";
    let legacy = svc
        .dbs
        .accounts
        .query(sql, args![pubkey.as_str(), given])
        .await
        .map_err(db_err)?;
    for r in legacy.iter() {
        found.push(RecoveryKey {
            id: LEGACY_KEY_ID.to_string(),
            drive: r.str("id"),
            pubkey: r.str("recovery_pubkey"),
            label: KIT_LABEL.to_string(),
            created_at: None,
            mac: r.opt_str("recovery_mac"),
            legacy: true,
        });
    }
    if found.iter().any(|k| k.mac.is_none()) {
        return Err(drives::unverified("recovery key", true));
    }
    // keys MAC'd by a generation that is not retired (RCONTROL17 RC3); the challenge above is
    // this server's own and stored nowhere, so any held master makes it
    let verifying = svc.verifying_masters(now).await?;
    let mut named: Vec<(String, String)> = found
        .into_iter()
        .filter(|k| k.verified(&verifying))
        .map(|k| (k.drive, k.id))
        .collect();
    named.sort();
    named.dedup();
    let listed: Vec<J> = named
        .iter()
        .map(|(drive, key)| json!({"drive_id": drive, "key_id": key}))
        .collect();
    Ok(Response::json(200, json!({ "drives": listed })))
}
