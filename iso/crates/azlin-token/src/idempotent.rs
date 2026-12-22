//! Requests that grant something are answered once. The client names a request by an
//! [`IdempotencyKey`] in `x-azlin-idempotency`, made before its first try and sent again with
//! every retry; the first answer is kept, and the same request from the same caller gets that
//! answer again instead of a second grant (its first answer was lost on the way).
//!
//! The kept answer is written in the same transaction as the request's own writes, so a grant
//! and its answer exist together or not at all. An answer holding a drive token keeps only the
//! token's family: a repeat rotates that family once more, so no usable token rests in the
//! database, and a family whose token was used already is not handed out again
//! ([`ALREADY_ANSWERED`]). Each kept answer carries a token master's MAC: one a database writer
//! planted points no repeat at a family of its choice. An app's request without the header is
//! refused ([`IDEMPOTENCY_REQUIRED`]); an operator tool's (no `x-azlin-client`) gets a key of its
//! own that nothing repeats.

use azlin_contract::{
    IdempotencyKey, IdempotentScope, ALREADY_ANSWERED, IDEMPOTENCY_HEADER, IDEMPOTENCY_KEY_REUSED,
    IDEMPOTENCY_REQUIRED,
};
use azlin_proto::hrana::{Check, HranaError, HttpPost, Rows, Stmt, StmtKind, Tx, TxError, Value};
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::{args, rowsig};
use serde::{Deserialize, Serialize};
use serde_json::Value as J;

use crate::{db_err, Request, Response, Service};

/// How many days a kept answer may be asked for again; the retention drops it after.
pub const ANSWERS_KEPT_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(30);

/// What a kept answer says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Kept {
    /// An answer without a secret, sent again as it was.
    Answer { status: u16, body: J },
    /// An answer with a token of the family `family` at `generation`: a repeat finds the family
    /// still there, unused, rotates it once more and answers `body` with that token, as
    /// `status`.
    Family {
        family: String,
        generation: i64,
        status: u16,
        body: J,
    },
    /// An answer without a secret to the request whose body hashes to `request`
    /// ([`request_hash`]; a checkout's order): the same body gets it again, another body under
    /// the same key is refused ([`Kept::answer_to`]).
    Request {
        request: String,
        status: u16,
        body: J,
    },
}

/// What a [`Kept::Request`] knows its request by: SHA-256 of the body as it was sent.
pub(crate) fn request_hash(body: &[u8]) -> String {
    hash_hex(body)
}

impl Kept {
    /// This kept answer sent again to the request whose body hashes to `request`: a
    /// [`Kept::Request`] of another body is refused ([`IDEMPOTENCY_KEY_REUSED`], 422: a key names
    /// one request, so nothing is made for the second).
    pub(crate) fn answer_to(self, request: &str) -> Response {
        match self {
            Kept::Request {
                request: first,
                status,
                body,
            } => {
                if first == request {
                    Response::json(status, body)
                } else {
                    let why = "this x-azlin-idempotency key named another request";
                    Response::error(422, IDEMPOTENCY_KEY_REUSED, why)
                }
            }
            Kept::Answer { status, body } => Response::json(status, body),
            Kept::Family { .. } => {
                Response::error(500, "internal", "this kept answer names a token family")
            }
        }
    }
}

/// When the kept answer of a write may be written: the transaction is refused otherwise, and
/// with it the request's writes ([`Committed::GuardFailed`]). A check of the transaction
/// (`hrana::Check`, RF5).
pub(crate) enum Guard {
    /// Always.
    Always,
    /// Only when the statement just before it changed a row (a compare-and-swap that held).
    Changed,
    /// Only while the query (`select 1 from ...`, its arguments) finds a row when the
    /// transaction runs it, after the request's own statements.
    Exists(&'static str, Vec<Value>),
    /// Only while the check holds before the request's own statements run (what they are about
    /// to change, as it was read: ARCH27 K2-24).
    First(Check),
}

/// How a request's writes ended.
pub(crate) enum Committed {
    /// Written, with the rows of the request's own statements in order.
    Written(Vec<Rows>),
    /// The same request came first: its answer.
    Repeat(Kept),
    /// The guard did not hold: nothing was written.
    GuardFailed,
}

/// One request's idempotency: its scope, the hash of its key and the hash of its caller.
pub(crate) struct Once {
    /// [`IdempotentScope::as_str`].
    scope: &'static str,
    key_hash: String,
    caller_hash: String,
    /// Whether the client named the request (a key of the server's own repeats nothing).
    named: bool,
}

/// What a kept answer's MAC covers: the request it answers and the answer.
fn answer_msg(scope: &str, key_hash: &str, caller_hash: &str, answer: &str) -> Vec<u8> {
    rowsig::Msg::new("idempotent_answers")
        .text(scope)
        .text(key_hash)
        .text(caller_hash)
        .text(answer)
        .bytes()
}

fn hash_hex(bytes: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::sha256(bytes))
}

/// The refusal of a repeat whose grant is in use: the first answer reached the caller.
pub(crate) fn already_answered() -> Response {
    let why = "this request was answered before and its grant is in use";
    Response::error(409, ALREADY_ANSWERED, why)
}

impl Once {
    /// The request `req` of `scope` by `caller` (a name of what the caller proved: its family,
    /// its claim ticket's hash, its recovery key). A header that is no key is refused.
    pub(crate) fn of(
        req: &Request,
        scope: IdempotentScope,
        caller: &str,
    ) -> Result<Once, Response> {
        let (key, named) = match req.header(IDEMPOTENCY_HEADER) {
            Some(text) => {
                let key = IdempotencyKey::parse(text).map_err(|_| {
                    let why = "x-azlin-idempotency: 22 characters of base64url";
                    Response::error(400, "bad_request", why)
                })?;
                (*key.as_bytes(), true)
            }
            // An app names every grant (the kit does on every try); only a caller that is no
            // app, an operator's tool, may leave the key out.
            None if req.header(azlin_contract::CLIENT_HEADER).is_some() => {
                let why = "a grant needs its x-azlin-idempotency key";
                return Err(Response::error(400, IDEMPOTENCY_REQUIRED, why));
            }
            None => {
                let mut own = [0u8; 16];
                own.copy_from_slice(&azlin_proto::random_vec(16));
                (own, false)
            }
        };
        Ok(Once {
            scope: scope.as_str(),
            key_hash: hash_hex(&key),
            caller_hash: hash_hex(caller.as_bytes()),
            named,
        })
    }

    /// The request `req` of `scope` by `caller`, when the client named it: `None` without the
    /// header (an app that names none is served as before, nothing is kept). A header that is no
    /// key is refused.
    pub(crate) fn if_named(
        req: &Request,
        scope: IdempotentScope,
        caller: &str,
    ) -> Result<Option<Once>, Response> {
        let Some(text) = req.header(IDEMPOTENCY_HEADER) else {
            return Ok(None);
        };
        let key = IdempotencyKey::parse(text).map_err(|_| {
            let why = "x-azlin-idempotency: 22 characters of base64url";
            Response::error(400, "bad_request", why)
        })?;
        Ok(Some(Once {
            scope: scope.as_str(),
            key_hash: hash_hex(key.as_bytes()),
            caller_hash: hash_hex(caller.as_bytes()),
            named: true,
        }))
    }

    /// The kept answer of this request, if it came before within [`ANSWERS_KEPT_DAYS`]. One
    /// whose MAC no held master verifies is refused, never answered.
    pub(crate) async fn kept<H: HttpPost>(
        &self,
        svc: &Service<H>,
        now: i64,
    ) -> Result<Option<Kept>, Response> {
        if !self.named {
            return Ok(None);
        }
        self.lookup(svc, now).await
    }

    /// The kept answer under this request's key, named by the client or not (a key of the
    /// server's own is this try's alone: finding it says this try's writes went in).
    async fn lookup<H: HttpPost>(
        &self,
        svc: &Service<H>,
        now: i64,
    ) -> Result<Option<Kept>, Response> {
        let sql = "select answer, mac from idempotent_answers where scope = ? and key_hash = ? and caller_hash = ? and day >= ?";
        let since = now.div_euclid(86_400) - ANSWERS_KEPT_DAYS.to_i64();
        let which = args![
            self.scope,
            self.key_hash.as_str(),
            self.caller_hash.as_str(),
            since
        ];
        // a database without the table is a database behind the code, not a request without a
        // kept answer: its repeat would be granted again (REVIEW28 X-AR3-N6)
        let rows = svc.dbs.accounts.query(sql, which).await.map_err(db_err)?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let answer = row.str("answer");
        let mac = row.opt_str("mac");
        let msg = answer_msg(self.scope, &self.key_hash, &self.caller_hash, &answer);
        if !rowsig::mac_ok(&svc.verifying_masters(now).await?, &msg, mac.as_deref()) {
            crate::log_err("idempotent answer: a row no master MAC'd");
            return Err(Response::error(401, "unauthorized", "unknown request"));
        }
        let kept = serde_json::from_str(&answer)
            .map_err(|_| Response::error(500, "internal", "a kept answer does not read"))?;
        Ok(Some(kept))
    }

    /// The statement that keeps `kept` as this request's answer from now on (a repeat's family
    /// at its new generation): it changes the answer only when the statement before it in its
    /// transaction changed a row (the rotation that made that generation).
    pub(crate) async fn kept_again<H: HttpPost>(
        &self,
        svc: &Service<H>,
        kept: &Kept,
    ) -> Result<Stmt, Response> {
        let master = svc.current_master().await?;
        let answer = serde_json::to_string(kept)
            .map_err(|e| Response::error(500, "internal", e.to_string()))?;
        let scope = self.scope;
        let msg = answer_msg(scope, &self.key_hash, &self.caller_hash, &answer);
        let mac = rowsig::row_mac(&master, &msg);
        Ok(Stmt::new(
            "update idempotent_answers set answer = ?, mac = ? where scope = ? and key_hash = ? and caller_hash = ? and changes() > 0",
            args![
                answer,
                mac,
                scope,
                self.key_hash.as_str(),
                self.caller_hash.as_str()
            ],
        ))
    }

    /// Writes `before`, the kept answer `kept` (only as `guard` allows) and `after` in one
    /// transaction. The same request written meanwhile answers [`Committed::Repeat`].
    ///
    /// `before` is a [`Tx`] - the request's own statements and the checks that belong between
    /// them (RF23: the claim of a pool slot is its first step) - or a list of statements, which
    /// is a `Tx` with no check. The rows of [`Committed::Written`] are those of its writes.
    ///
    /// The guard is a check of the transaction (`hrana::Check`, RF5): one that does not hold
    /// writes nothing ([`Committed::GuardFailed`]).
    pub(crate) async fn commit<H: HttpPost>(
        &self,
        svc: &Service<H>,
        before: impl Into<Tx>,
        guard: Guard,
        after: Vec<Stmt>,
        kept: &Kept,
        now: i64,
    ) -> Result<Committed, Response> {
        self.commit_why(svc, before, guard, after, kept, now)
            .await
            .map(|(done, _)| done)
    }

    /// [`Once::commit`], and for a transaction a check refused ([`Committed::GuardFailed`]) what
    /// the check said: a caller whose `before` holds more than one check (the pool slot's claim
    /// and the voucher's spend, ARCH28 RF24) tells them apart by it - a slot taken meanwhile is
    /// picked again, a voucher spent meanwhile is refused. `None` for every other end.
    pub(crate) async fn commit_why<H: HttpPost>(
        &self,
        svc: &Service<H>,
        before: impl Into<Tx>,
        guard: Guard,
        after: Vec<Stmt>,
        kept: &Kept,
        now: i64,
    ) -> Result<(Committed, Option<String>), Response> {
        let before: Tx = before.into();
        let master = svc.current_master().await?;
        let answer = serde_json::to_string(kept)
            .map_err(|e| Response::error(500, "internal", e.to_string()))?;
        let scope = self.scope;
        let msg = answer_msg(scope, &self.key_hash, &self.caller_hash, &answer);
        let mac = rowsig::row_mac(&master, &msg);
        let day = now.div_euclid(86_400);
        let record = Stmt::new(
            "insert into idempotent_answers(scope, key_hash, caller_hash, answer, mac, day) values(?, ?, ?, ?, ?, ?)",
            args![
                scope,
                self.key_hash.as_str(),
                self.caller_hash.as_str(),
                answer,
                mac,
                day
            ],
        );
        // the writes of the request's own steps: a check has no row to give back
        let n = before.len();
        let mut tx = Tx::new();
        tx.push(Stmt::new(crate::schema_table("idempotent_answers"), vec![]));
        if let Guard::First(c) = &guard {
            tx.check(c.clone(), "the guard of the request");
        }
        tx.merge(before);
        match guard {
            Guard::Always | Guard::First(_) => {}
            Guard::Changed => {
                tx.check(Check::ChangedAny, "the guard of the request");
            }
            Guard::Exists(query, a) => {
                tx.check(Check::Exists(query.into(), a), "the guard of the request");
            }
        }
        tx.push(record);
        tx.extend(after);
        match svc.dbs.accounts.commit(&tx).await {
            Ok(rows) => {
                // the request's own statements: without the table's and the answer's
                let own = rows
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 0 && *i != n + 1)
                    .map(|(_, r)| r)
                    .collect();
                Ok((Committed::Written(own), None))
            }
            Err(TxError::Refused(why)) => Ok((Committed::GuardFailed, Some(why))),
            Err(TxError::Failed(HranaError::Stmt(msg, _)))
                if StmtKind::of_message(&msg) == StmtKind::Unique
                    && msg.contains("idempotent_answers") =>
            {
                match self.kept(svc, now).await? {
                    Some(kept) => Ok((Committed::Repeat(kept), None)),
                    None => Err(Response::error(503, "try_again", "try the request again")),
                }
            }
            // ARCH27 K2-16: the answer was lost and the writes may have gone in. The kept
            // answer is written in the same transaction, so finding this request's own says they
            // did: answered as a repeat. Not found, it is unknown (they may still land): the
            // caller compensates nothing (and, since the pool slot is taken by the commit itself,
            // there is nothing to compensate: ARCH28 RF13 step 3, RF24).
            Err(TxError::Failed(e)) if e.may_have_applied() => match self.lookup(svc, now).await {
                Ok(Some(found)) if found == *kept => Ok((Committed::Repeat(found), None)),
                _ => Err(db_err(e)),
            },
            Err(TxError::Failed(e)) => Err(db_err(e)),
        }
    }
}
