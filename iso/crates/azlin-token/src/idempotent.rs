//! An order is made once. The client names a request by an [`IdempotencyKey`] in
//! `x-azlin-idempotency`, made before its first try and sent again with every retry; the first
//! answer is kept, and the same request from the same caller gets that answer again instead of a
//! second order (its first answer was lost on the way).
//!
//! The kept answer is written in the same transaction as the request's own writes, so an order
//! and its answer exist together or not at all. Each kept answer carries a token master's MAC, so
//! nobody who can write the database makes up one. A request without the header is served and
//! nothing is kept for it.

use azlin_contract::{
    IdempotencyKey, IdempotentScope, IDEMPOTENCY_HEADER, IDEMPOTENCY_KEY_REUSED,
};
use azlin_proto::hrana::{HranaError, HttpPost, Rows, Stmt, StmtKind, Tx, TxError};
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
        }
    }
}

/// How a request's writes ended.
pub(crate) enum Committed {
    /// Written, with the rows of the request's own statements in order.
    Written(Vec<Rows>),
    /// The same request came first: its answer.
    Repeat(Kept),
    /// A check of the request's own writes did not hold: nothing was written.
    Refused,
}

/// One request's idempotency: its scope, the hash of its key and the hash of its caller.
pub(crate) struct Once {
    /// [`IdempotentScope::as_str`].
    scope: &'static str,
    key_hash: String,
    caller_hash: String,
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

impl Once {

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
        }))
    }

    /// The kept answer of this request, if it came before within [`ANSWERS_KEPT_DAYS`]. One
    /// whose MAC no held master verifies is refused, never answered.
    pub(crate) async fn kept<H: HttpPost>(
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
        // kept answer: its repeat would be made again (REVIEW28 X-AR3-N6)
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

    /// Writes `before` and the kept answer `kept` in one transaction. The same request written
    /// meanwhile answers [`Committed::Repeat`].
    ///
    /// `before` is a [`Tx`] - the request's own statements and the checks that belong between
    /// them - or a list of statements, which is a `Tx` with no check. The rows of
    /// [`Committed::Written`] are those of its writes.
    pub(crate) async fn commit<H: HttpPost>(
        &self,
        svc: &Service<H>,
        before: impl Into<Tx>,
        kept: &Kept,
        now: i64,
    ) -> Result<Committed, Response> {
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
        tx.merge(before);
        tx.push(record);
        match svc.dbs.accounts.commit(&tx).await {
            Ok(rows) => {
                // the request's own statements: without the table's and the answer's
                let own = rows
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 0 && *i != n + 1)
                    .map(|(_, r)| r)
                    .collect();
                Ok(Committed::Written(own))
            }
            Err(TxError::Refused(_)) => Ok(Committed::Refused),
            Err(TxError::Failed(HranaError::Stmt(msg, _)))
                if StmtKind::of_message(&msg) == StmtKind::Unique
                    && msg.contains("idempotent_answers") =>
            {
                match self.kept(svc, now).await? {
                    Some(kept) => Ok(Committed::Repeat(kept)),
                    None => Err(Response::error(503, "try_again", "try the request again")),
                }
            }
            // ARCH27 K2-16: the answer was lost and the writes may have gone in. The kept
            // answer is written in the same transaction, so finding this request's own says they
            // did: answered as a repeat. Not found, it is unknown (they may still land): the
            // caller compensates nothing.
            Err(TxError::Failed(e)) if e.may_have_applied() => match self.kept(svc, now).await {
                Ok(Some(found)) if found == *kept => Ok(Committed::Repeat(found)),
                _ => Err(db_err(e)),
            },
            Err(TxError::Failed(e)) => Err(db_err(e)),
        }
    }
}
