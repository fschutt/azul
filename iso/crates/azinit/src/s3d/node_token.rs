//! The node's own Turso token. Node tokens expire. Before that, the token server's upkeep (or
//! `azctl node token renew`) mints the next one and delivers it sealed through Turso itself, and
//! the old token keeps working until then.
//!
//! Every [`LOOK_EVERY_SECS`] the node reads its newest `node_tokens` row and unseals it with its box
//! key. The program that asks the control database ([`super::node_rows`]) takes the token when it
//! lasts longer than the one in use and answers a query, and sends every later request with it (no
//! restart needed). The node stores it in node.toml the same way the admin token is stored, so a
//! reboot starts with it. A token that ends within [`WARN_BEFORE_SECS`] is an
//! `azlin::control_token` event once a day.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::sync::Arc;

use azlin_proto::hrana::HranaError;
use azlin_proto::keys::BoxKey;
use azlin_proto::units::UnixSecs;

use super::admin::ConfigRequest;
use super::node_rows::{Taken, Then, TokenFrom, Way};
use super::Node;
use crate::util::http::ControlClient;

/// How often the node looks for a renewed token.
pub const LOOK_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);
/// A token this close to its end is reported every day: its renewal (4 days ahead, hourly) has
/// failed for a day. Node tokens live 7 days (ARCH27 C17).
pub const WARN_BEFORE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3 * 86_400);

/// How loud a token ending at `ends` is at `now`: a warning within [`WARN_BEFORE_SECS`], an error
/// on its last day. An expired token cannot read `node_tokens`, so the node can no longer take a
/// renewal by itself; `azctl node token renew` must reach it before that.
pub fn expiry_level(ends: i64, now: i64) -> Option<log::Level> {
    let left = ends.saturating_sub(now);
    if left < 86_400 {
        Some(log::Level::Error)
    } else if left < WARN_BEFORE_SECS.to_i64() {
        Some(log::Level::Warn)
    } else {
        None
    }
}

/// Whether a token ending at `candidate_exp` replaces `current`: only one that lasts longer; a
/// current token without an end (`expiration=never`) is kept.
pub fn takes(current: &str, candidate_exp: Option<i64>) -> bool {
    match (azlin_proto::hrana::jwt_exp(current), candidate_exp) {
        (Some(now_ends), Some(then_ends)) => then_ends > now_ends,
        _ => false,
    }
}

/// A `node_tokens` row's token, unsealed with the node's box key.
pub fn unseal(sealed: &str, box_secret: &BoxKey) -> Result<String, String> {
    let bytes = box_secret
        .unseal_b64(sealed)
        .map_err(|e| format!("the row does not open with this node's key: {e}"))?;
    String::from_utf8(bytes).map_err(|e| format!("not a token: {e}"))
}

/// The way to the program that has the token of `client`.
fn way_of(client: &ControlClient) -> Result<&Way, String> {
    client.http().way().ok_or_else(|| {
        "this client has a token of its own, and no program that takes another one".to_string()
    })
}

/// When the token of `client` ends, in seconds since 1970. None: it has no end, or nobody could say it
/// just now.
pub async fn ends(client: &ControlClient) -> Option<i64> {
    match client.http().way() {
        Some(way) => way.token_ends().await.unwrap_or_else(|why| {
            log::debug!(target: "azlin::control_token", "{why}");
            None
        }),
        None => super::status::token_until(client.token().as_deref()),
    }
}

/// The node.toml change that keeps `token` across a reboot.
pub fn persist_request(token: &str) -> ConfigRequest {
    ConfigRequest {
        id: super::admin::request_id(),
        control_token: Some(token.into()),
        ..Default::default()
    }
}

/// Stores `pending` (a renewed token in use that node.toml did not take) in node.toml at `target`:
/// none once it is there, else the same token for the next look. A reboot with the old token, which
/// may have expired by then, would leave the node unable to read `node_tokens` (RF3: the persist was
/// tried once, at the switch, and never again).
pub async fn persist_pending(
    target: &super::admin::Persist,
    pending: Option<String>,
) -> Option<String> {
    let token = pending?;
    match super::admin::persist(target, &persist_request(&token)).await {
        Ok(()) => {
            log::info!(target: "azlin::control_token", "the renewed token is in node.toml now");
            None
        }
        Err(e) => {
            log::warn!(target: "azlin::control_token", "the renewed token is in use but not in node.toml: {e}; again at the next look");
            Some(token)
        }
    }
}

/// Why a look read nothing it could act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// The control database lacks `node_tokens` or one of its columns: its schema is behind this
    /// release (`azctl schema apply`). It is no "nothing to renew from" (the arm that read it so, by
    /// SQLite's English, said nothing at all): a node cannot take a renewed token from a table that is
    /// not there, and its own token ends on schedule - so it pages, as `schema_behind`
    /// ([`one_look`]), instead of waiting in silence (X-AR3-N6, class A).
    Behind(String),
    /// Any other failure: said once, and asked again at the next look.
    Failed(String),
}

impl Unread {
    /// What a failed statement is, by the database layer's classification and never by a search of its
    /// English ([`HranaError::is_schema_gap`]).
    fn of(e: &HranaError) -> Unread {
        if e.is_schema_gap() {
            Unread::Behind(e.to_string())
        } else {
            Unread::Failed(e.to_string())
        }
    }
}

/// What a look that switched reports: when the new token ends, and the token itself when node.toml
/// did not take it.
type Switched = (Option<i64>, Option<String>);

/// One look: the newest row, taken when it lasts longer and answers. `Ok(Some((exp, pending)))`
/// when the node switched; `pending` is the token when node.toml did not take it; `Ok(None)` when
/// the table holds nothing newer for this node. A table or a column the database lacks is
/// [`Unread::Behind`], never `Ok(None)`.
async fn look(
    client: &ControlClient,
    node_id: i64,
    box_secret: &BoxKey,
    persist: &super::admin::Persist,
) -> Result<Option<Switched>, Unread> {
    let rows = client
        .query(
            "select sealed, not_after from node_tokens where node_id = ? order by not_after desc limit 1",
            azlin_proto::args![node_id],
        )
        .await
        .map_err(|e| Unread::of(&e))?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let candidate = unseal(&row.str("sealed"), box_secret).map_err(Unread::Failed)?;
    // it is tried before anything relies on it
    let taken = way_of(client)
        .map_err(Unread::Failed)?
        .offer(&candidate, TokenFrom::Renewed, Then::Use)
        .await
        .map_err(Unread::Failed)?;
    match taken {
        Taken::Right { ends } => {
            let pending = persist_pending(persist, Some(candidate)).await;
            Ok(Some((ends, pending)))
        }
        // the row is the token in use, or an older one
        Taken::Kept(_) => Ok(None),
        Taken::NoAnswer(why) => Err(Unread::Failed(format!(
            "the renewed token does not answer: {why}"
        ))),
    }
}

/// What the loop remembers between two looks.
#[derive(Debug, Default)]
pub struct Memory {
    /// A renewed token in use that node.toml did not take yet.
    pending: Option<String>,
    /// The failure the last look said, so the same one is said once.
    last_error: Option<String>,
    /// When `schema_behind` was last said in this spell (this node's clock; none: the table read
    /// since, or it was never said): the page closes a day after the last notice, so it is said again
    /// every [`super::offsite::NOTICE_EVERY`] while the database stays behind, and at once when a new
    /// spell begins.
    behind_said: Option<UnixSecs>,
}

/// One pass of the loop's look at `t` (this node's clock, [`crate::util::now`]): store what node.toml
/// did not take, look, and say what the look says - a renewal, a failure (once), or a schema that is
/// behind (an event that pages, at most once an hour). [`token_loop`] calls this and nothing else
/// about a look.
pub(crate) async fn one_look(
    client: Option<&ControlClient>,
    node_id: i64,
    box_secret: &BoxKey,
    persist: &super::admin::Persist,
    memory: &mut Memory,
    t: UnixSecs,
) {
    memory.pending = persist_pending(persist, memory.pending.take()).await;
    let looked = match client {
        Some(client) => look(client, node_id, box_secret, persist).await,
        None => Ok(None),
    };
    match looked {
        Ok(Some((exp, unstored))) => {
            let until = exp.map(azlin_proto::time::rfc3339).unwrap_or_default();
            log::warn!(target: "azlin::control_token", "renewed Turso token in use, until {until}");
            // a newer token supersedes an older one still waiting for node.toml
            memory.pending = unstored;
            memory.last_error = None;
            memory.behind_said = None;
        }
        Ok(None) => {
            memory.last_error = None;
            // the table reads: a spell of a schema that was behind is over, and the next absence says so
            // at once
            memory.behind_said = None;
        }
        Err(Unread::Behind(why)) => {
            if super::offsite::notice_due(t, memory.behind_said) {
                crate::event!(
                    log::Level::Error,
                    "schema_behind",
                    "the control database lacks a table or a column the node's token renewal reads (node_tokens): this node cannot take a renewed Turso token until `azctl schema apply` has brought the database to the schema of this release, and its token ends on schedule; it says so again in an hour"
                );
                memory.behind_said = Some(t);
            }
            memory.last_error = Some(why);
        }
        Err(Unread::Failed(e)) => {
            if memory.last_error.as_deref() != Some(e.as_str()) {
                log::warn!(target: "azlin::control_token", "{e}");
            }
            memory.last_error = Some(e);
        }
    }
}

/// Whether a token the operator hands this node directly ([`give`]) checks: `sig` (base64) is a
/// signature of trusted, unretired generation `gen` over [`control_token_message`] of this node
/// and `token`. A node that trusts no generation takes none (nothing to check it with).
///
/// [`control_token_message`]: azlin_proto::master::control_token_message
pub fn given_ok(
    trust: &azlin_proto::master::Trust,
    node_id: i64,
    token: &str,
    gen: u32,
    sig: &str,
    now: i64,
    overlap: i64,
) -> Result<(), String> {
    if trust.is_legacy() {
        return Err(
            "this node trusts no token-master generation: a given token cannot be checked".into(),
        );
    }
    if !trust.accepts(gen, now, overlap) {
        return Err(format!("generation {gen} is not trusted here (or retired)"));
    }
    let pin = trust
        .pin(gen)
        .ok_or_else(|| format!("generation {gen} is not trusted here"))?;
    let msg = azlin_proto::master::control_token_message(node_id, token);
    azlin_proto::keys::ed::verify_b64(&pin.pubkey, &msg, sig)
        .map_err(|_| format!("the signature of generation {gen} does not verify"))
}

/// What `POST /admin/control-token` asks for, from its body (X-DELTA-NODE-DATA-18): the shared
/// [`azlin_proto::admin_doc::ControlTokenRequest`], read as a JSON object. A missing key, one of
/// another type and a body that is no JSON object are a 400 that says what serde saw (they were
/// "empty" by `unwrap_or_default` of a `serde_json::Value`); an empty token or signature is a 400
/// too. The token is trimmed.
pub fn control_token_asked(body: &[u8]) -> Result<(String, u32, String), super::admin::AdminError> {
    use super::admin::AdminError;
    let req: azlin_proto::admin_doc::ControlTokenRequest =
        azlin_proto::admin_doc::parse_object(body).map_err(|e| {
            AdminError::BadRequest(azlin_proto::scrub::serde_message(&e.to_string()))
        })?;
    let token = req.token.expose().trim().to_string();
    if token.is_empty() || req.sig.is_empty() {
        return Err(AdminError::BadRequest(
            "token, gen and sig are needed".into(),
        ));
    }
    Ok((token, req.gen, req.sig))
}

/// `POST /admin/control-token {"token": .., "gen": .., "sig": ..}` (M10, `azctl node token
/// give`): a Turso token the operator hands the node over the admin API, for when the one it holds
/// is refused (a database made again, its tokens rotated) and it can no longer read
/// `node_tokens`. Signed by a token-master generation the node trusts ([`given_ok`]); it must
/// answer before it replaces the one in use (unless that one still answers and lasts longer); it
/// goes into node.toml as a renewal does. When it ends, if it has an end.
pub async fn give(node: &Node, body: &[u8]) -> Result<Option<i64>, super::admin::AdminError> {
    use super::admin::AdminError;
    let (token, gen, sig) = control_token_asked(body)?;
    let sig = sig.as_str();
    let Some(client) = node.control.client() else {
        return Err(AdminError::BadRequest(
            "this node has no control plane".into(),
        ));
    };
    let u = node.control.get();
    given_ok(
        &u.trust,
        node.node_id as i64,
        &token,
        gen,
        sig,
        crate::util::now(),
        u.overlap,
    )
    .map_err(AdminError::BadRequest)?;
    let way = way_of(client).map_err(AdminError::BadRequest)?;
    let judged = |taken: Taken| match taken {
        Taken::Right { ends } => Ok(ends),
        Taken::Kept(why) => Err(why),
        Taken::NoAnswer(why) => Err(format!("the given token does not answer: {why}")),
    };
    way.offer(&token, TokenFrom::Given, Then::Say)
        .await
        .and_then(judged)
        .map_err(AdminError::BadRequest)?;
    super::admin::persist(&node.admin.persist, &persist_request(&token)).await?;
    // node.toml has it now: whatever happens here, the next start uses it
    let ends = way
        .offer(&token, TokenFrom::Given, Then::Use)
        .await
        .and_then(judged)
        .map_err(|why| {
            AdminError::BadRequest(format!(
                "the token is in node.toml and counts from the next start of this server on, but not yet: {why}"
            ))
        })?;
    log::warn!(target: "azlin::control_token", "a Turso token given by the operator is in use");
    Ok(ends)
}

/// Why a given token does not replace `current` (none: it does): an older token, replayed, does
/// not push out the one in use while that one still answers (`answers`, asked only then) and
/// lasts as long or longer ([`takes`]). The same token again, or none in use, is taken.
pub async fn keeps_current<F, Fut>(
    current: &str,
    given: &str,
    given_exp: Option<i64>,
    answers: F,
) -> Option<String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    if current.is_empty() || current == given || takes(current, given_exp) {
        return None;
    }
    answers()
        .await
        .then(|| "the token in use still answers and lasts as long or longer".to_string())
}

/// The node's loop (spawned by `s3d::start` when it has a control plane).
pub async fn token_loop(node: Arc<Node>) {
    let mut warned_day = -1;
    let mut memory = Memory::default();
    loop {
        let now = crate::util::now();
        let box_secret = node.cfg.seed.box_key();
        one_look(
            node.control.client(),
            node.node_id as i64,
            &box_secret,
            &node.admin.persist,
            &mut memory,
            UnixSecs::new(now),
        )
        .await;
        let ends = match node.control.client() {
            Some(client) => ends(client).await,
            None => None,
        };
        if let Some(ends) = ends {
            let day = now.div_euclid(86_400);
            if let Some(level) = expiry_level(ends, now) {
                // a warning once a day; the last day's error every pass (10 minutes)
                if day != warned_day || level == log::Level::Error {
                    warned_day = day;
                    let days = ends.saturating_sub(now).div_euclid(86_400);
                    log::log!(target: "azlin::control_token", level, "the node's Turso token ends in {days} days and none newer is in node_tokens: `azctl node token renew`");
                }
            }
        }
        tokio::time::sleep(LOOK_EVERY_SECS.to_duration()).await;
    }
}

#[cfg(test)]
mod tests {
    use azlin_proto::keys::{seal_to_b64, Seed};
    use azlin_proto::node_toml::NodeToml;

    use super::*;

    /// X-DELTA-NODE-DATA-18, `POST /admin/control-token` through `control_token_asked` (the reader
    /// `give` calls): the body was a `serde_json::Value` read with `unwrap_or_default`, the ninth
    /// hand-parsed admin body, so a key of another type read as empty and the gate of the other eight
    /// did not see it. It is `ControlTokenRequest` now: the three keys are needed and typed, the
    /// token is trimmed, an empty token or signature and a body that is no object are a 400.
    #[test]
    fn x_delta_node_data_18_the_control_token_body_is_its_typed_request() {
        use super::super::admin::AdminError;
        let ok =
            control_token_asked(br#"{"token": "  eyJ.a.b  ", "gen": 3, "sig": "c2ln"}"#).unwrap();
        assert_eq!(ok, ("eyJ.a.b".to_string(), 3, "c2ln".to_string()));
        for bad in [
            r#"{}"#,
            r#"{"token": "t", "gen": 3}"#,
            r#"{"token": "t", "sig": "s"}"#,
            r#"{"token": 7, "gen": 3, "sig": "s"}"#,
            r#"{"token": "t", "gen": "3", "sig": "s"}"#,
            r#"{"token": "t", "gen": -1, "sig": "s"}"#,
            r#"{"token": "t", "gen": 4294967296, "sig": "s"}"#,
            r#"["t", 3, "s"]"#,
            r#"null"#,
            r#""#,
            r#"not json"#,
        ] {
            assert!(
                matches!(
                    control_token_asked(bad.as_bytes()),
                    Err(AdminError::BadRequest(_))
                ),
                "{bad} was taken"
            );
        }
        // empty parts are the old message
        for empty in [
            r#"{"token": "   ", "gen": 3, "sig": "s"}"#,
            r#"{"token": "t", "gen": 3, "sig": ""}"#,
        ] {
            match control_token_asked(empty.as_bytes()) {
                Err(AdminError::BadRequest(why)) => {
                    assert_eq!(why, "token, gen and sig are needed")
                }
                other => panic!("{empty}: {other:?}"),
            }
        }
        // the request azctl builds is the request the node reads
        let sent = serde_json::to_vec(&azlin_proto::admin_doc::ControlTokenRequest {
            token: "t".into(),
            gen: 9,
            sig: "s".into(),
        })
        .unwrap();
        assert_eq!(
            control_token_asked(&sent).unwrap(),
            ("t".to_string(), 9, "s".to_string())
        );
    }

    /// TESTREVIEW27 (node_token.rs:335, :290): give()'s check against an older token replayed.
    /// An older (or equally long) token is refused while the one in use still answers, and the
    /// one in use is asked only then; once it no longer answers (a database made again) the
    /// given one is taken; a newer one, the same one again, or one given to a node holding none
    /// is taken without asking.
    #[tokio::test]
    async fn an_older_given_token_does_not_push_out_the_one_in_use() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = AtomicUsize::new(0);
        let answers = |ok: bool| {
            let asked = &asked;
            move || async move {
                asked.fetch_add(1, Ordering::SeqCst);
                ok
            }
        };
        let in_use = jwt(Some(2_000));
        let older = jwt(Some(1_000));
        let same_end = jwt(Some(2_000)).replace("h.", "h2.");
        let newer = jwt(Some(3_000));
        let why = keeps_current(&in_use, &older, Some(1_000), answers(true)).await;
        assert!(why.unwrap_or_default().contains("still answers"));
        assert!(
            keeps_current(&in_use, &same_end, Some(2_000), answers(true))
                .await
                .is_some()
        );
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert_eq!(
            keeps_current(&in_use, &older, Some(1_000), answers(false)).await,
            None,
            "the one in use no longer answers"
        );
        let before = asked.load(Ordering::SeqCst);
        assert_eq!(
            keeps_current(&in_use, &newer, Some(3_000), answers(true)).await,
            None
        );
        assert_eq!(
            keeps_current(&in_use, &in_use, Some(2_000), answers(true)).await,
            None
        );
        assert_eq!(
            keeps_current("", &older, Some(1_000), answers(true)).await,
            None
        );
        assert_eq!(
            asked.load(Ordering::SeqCst),
            before,
            "nothing asked for those"
        );
        // a token in use without an end is kept against any given one that answers
        let forever = jwt(None);
        assert!(keeps_current(&forever, &newer, Some(3_000), answers(true))
            .await
            .is_some());
    }

    fn jwt(exp: Option<i64>) -> String {
        let claims = match exp {
            Some(e) => format!(r#"{{"iat":1,"exp":{e},"id":"db"}}"#),
            None => r#"{"iat":1,"id":"db"}"#.to_string(),
        };
        format!("h.{}.s", azlin_proto::b64url(claims.as_bytes()))
    }

    /// RF3 (a K4 pattern): a renewed token whose node.toml write failed was in use, but its store
    /// was tried once and never again. A reboot came back with the old token, perhaps expired by
    /// then, and the node could no longer read node_tokens. It is tried again at each look until
    /// node.toml takes it.
    #[tokio::test]
    async fn rf3_a_renewed_token_node_toml_did_not_take_is_stored_at_the_next_look() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("esp").join("node.toml");
        let target = crate::s3d::admin::Persist::File(path.clone());
        let renewed = jwt(Some(2_000_000_000));
        // node.toml cannot be written now: the token stays pending
        let pending = persist_pending(&target, Some(renewed.clone())).await;
        assert_eq!(
            pending.as_deref(),
            Some(renewed.as_str()),
            "given up after one try"
        );
        // it can again: the next look stores it, and nothing is pending after
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, node_toml("old").to_toml()).unwrap();
        assert_eq!(persist_pending(&target, pending).await, None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&renewed), "{text}");
        assert!(!text.contains("\"old\""), "{text}");
        assert_eq!(persist_pending(&target, None).await, None);
    }

    /// X-AR3-N6 (class A, the arm of this file): a node whose control database lacks `node_tokens` -
    /// or a column of it - read "a database before `schema apply` made the table: nothing to renew
    /// from" as `Ok(None)`: no event, no line, and the node's Turso token ended on schedule a week
    /// later with the node dark and nothing said. Through the loop's own look over a database that
    /// lacks the table: the node says so as `schema_behind` (a paged kind) at its first look and then
    /// every hour, not at every look; a database that is down is a plain failure and no page; the
    /// table back ends the spell, and the next absence says so at once. On the old code the look is
    /// silent: "told at the first look and an hour later: [] left: 0 right: 2".
    #[tokio::test]
    async fn x_ar3_n6_a_node_whose_control_database_lacks_its_token_table_says_so_and_pages() {
        use crate::util::http::control_double::{Control, Mode};
        use azlin_proto::events::{EventClass, EventKind};
        let said = || -> Vec<crate::util::logging::Event> {
            crate::util::logging::tapped()
                .into_iter()
                .filter(|e| e.kind == "schema_behind")
                .collect()
        };
        let db = Control::new(Mode::LacksTable("node_tokens"));
        let client = db.store_client(7, Some(jwt(Some(2_000_000_000))));
        let persist = crate::s3d::admin::Persist::Nowhere("a test".into());
        let secret = BoxKey::generate();
        let mut memory = Memory::default();
        let t0 = 1_800_000_000;
        crate::util::logging::tap();
        // every ten minutes for an hour and ten: the first look says it, and the one an hour on
        for i in 0..8 {
            one_look(
                Some(&client),
                7,
                &secret,
                &persist,
                &mut memory,
                UnixSecs::new(t0 + i * 600),
            )
            .await;
        }
        let told = said();
        assert_eq!(
            told.len(),
            2,
            "told at the first look and an hour later, never at every look: {told:?}"
        );
        assert!(
            told[0].message.contains("node_tokens")
                && told[0].message.contains("azctl schema apply"),
            "{told:?}"
        );
        let kind = EventKind::parse("schema_behind").expect("the kind exists");
        assert_eq!(kind.class(), EventClass::Paged, "it pages");
        // a database that is down is a failure said once, and no page of the schema
        db.set(Mode::Down);
        crate::util::logging::tap();
        one_look(
            Some(&client),
            7,
            &secret,
            &persist,
            &mut memory,
            UnixSecs::new(t0 + 9_000),
        )
        .await;
        assert!(said().is_empty(), "a 503 is no schema gap");
        // the table is back: the spell is over, and nothing was kept as "none"
        db.set(Mode::Whole);
        one_look(
            Some(&client),
            7,
            &secret,
            &persist,
            &mut memory,
            UnixSecs::new(t0 + 9_600),
        )
        .await;
        // a new spell (a column this time) says so at once, an hour or not
        db.set(Mode::LacksColumn("sealed"));
        crate::util::logging::tap();
        one_look(
            Some(&client),
            7,
            &secret,
            &persist,
            &mut memory,
            UnixSecs::new(t0 + 10_200),
        )
        .await;
        assert_eq!(said().len(), 1, "a new spell says so at once");
        assert!(db.asked() >= 10, "every look asked the database");
    }

    /// One cadence, two spellings (X-AR3-N6): the leader's restore loop counts rounds
    /// (`SCHEMA_SAY_EVERY` of `RESTORE_ROUND`), the loops that count seconds say `schema_behind` every
    /// `NOTICE_EVERY`. The page closes a day after the last notice, so both are the hour, and a change
    /// of one that leaves the other behind is red here.
    #[test]
    fn x_ar3_n6_the_schema_behind_notice_is_said_every_hour_by_the_round_and_by_the_second() {
        let by_rounds = crate::s3d::repair::RESTORE_ROUND.as_secs()
            * u64::from(crate::s3d::repair::SCHEMA_SAY_EVERY);
        assert_eq!(
            by_rounds,
            super::super::offsite::NOTICE_EVERY.get(),
            "the restore loop and the node's other loops tell the schema's gap at one pace"
        );
    }

    #[test]
    fn a_token_near_its_end_is_a_warning_and_on_its_last_day_an_error() {
        // An expired token cannot read node_tokens any more, so the node can never take a
        // renewal by itself: the last day must page, not just warn.
        let day = 86_400;
        assert_eq!(expiry_level(100 * day, 0), None);
        // C17: a week-long token is renewed with 4 days left; a fresh one or one due for its
        // renewal is no warning, one whose renewal failed for a day is
        assert_eq!(expiry_level(6 * day, 0), None);
        assert_eq!(expiry_level(4 * day, 0), None);
        assert_eq!(expiry_level(3 * day - 1, 0), Some(log::Level::Warn));
        assert_eq!(expiry_level(day - 1, 0), Some(log::Level::Error));
        assert_eq!(expiry_level(-5, 0), Some(log::Level::Error), "ended");
    }

    #[test]
    fn a_given_token_needs_the_signature_of_a_trusted_generation_over_this_node_and_token() {
        use azlin_proto::master::{control_token_message, MasterKey, Pin, Trust, TrustMode};
        let master = MasterKey::new(1, [5; 32]);
        let trust = Trust {
            mode: TrustMode::Anchored,
            trusted: vec![Pin {
                gen: 1,
                pubkey: master.public_b64(),
                activated_at: 0,
            }],
            refused: Vec::new(),
        };
        let token = jwt(Some(2_000));
        let sig = master.sign_row(&control_token_message(7, &token));
        assert_eq!(given_ok(&trust, 7, &token, 1, &sig, 100, 3_600), Ok(()));
        assert!(
            given_ok(&trust, 8, &token, 1, &sig, 100, 3_600).is_err(),
            "another node's"
        );
        let other = jwt(Some(3_000));
        assert!(
            given_ok(&trust, 7, &other, 1, &sig, 100, 3_600).is_err(),
            "another token"
        );
        assert!(
            given_ok(&trust, 7, &token, 2, &sig, 100, 3_600).is_err(),
            "an unknown generation"
        );
        let stranger = MasterKey::new(1, [6; 32]);
        let forged = stranger.sign_row(&control_token_message(7, &token));
        assert!(
            given_ok(&trust, 7, &token, 1, &forged, 100, 3_600).is_err(),
            "another key"
        );
        let legacy = Trust {
            mode: TrustMode::Legacy,
            trusted: Vec::new(),
            refused: Vec::new(),
        };
        assert!(given_ok(&legacy, 7, &token, 1, &sig, 100, 3_600).is_err());
    }

    /// TESTREVIEW27 (node_token.rs:290): a pinned generation retired by its successor's
    /// activation and the overlap signs no given token any more; inside the overlap it does.
    #[test]
    fn a_given_token_of_a_retired_generation_is_refused() {
        use azlin_proto::master::{control_token_message, MasterKey, Pin, Trust, TrustMode};
        let (old, new) = (MasterKey::new(0, [4; 32]), MasterKey::new(1, [5; 32]));
        let trust = Trust {
            mode: TrustMode::Anchored,
            trusted: vec![
                Pin {
                    gen: 0,
                    pubkey: old.public_b64(),
                    activated_at: 0,
                },
                Pin {
                    gen: 1,
                    pubkey: new.public_b64(),
                    activated_at: 1_000,
                },
            ],
            refused: Vec::new(),
        };
        let token = jwt(Some(9_000));
        let by_old = old.sign_row(&control_token_message(7, &token));
        let overlap = 3_600;
        assert_eq!(
            given_ok(&trust, 7, &token, 0, &by_old, 1_000 + 60, overlap),
            Ok(()),
            "inside the overlap"
        );
        assert!(
            given_ok(&trust, 7, &token, 0, &by_old, 1_000 + overlap + 1, overlap).is_err(),
            "retired"
        );
        let by_new = new.sign_row(&control_token_message(7, &token));
        assert_eq!(
            given_ok(&trust, 7, &token, 1, &by_new, 1_000 + overlap + 1, overlap),
            Ok(())
        );
    }

    #[test]
    fn a_token_is_taken_only_when_it_lasts_longer() {
        let current = jwt(Some(1_000));
        assert!(takes(&current, Some(2_000)));
        assert!(!takes(&current, Some(900)), "an older one, replayed");
        assert!(!takes(&current, Some(1_000)));
        assert!(
            !takes(&current, None),
            "a candidate without exp is not judged"
        );
        assert!(
            !takes(&jwt(None), Some(2_000)),
            "a token that never ends is kept"
        );
    }

    #[test]
    fn a_row_opens_with_this_nodes_key_alone() {
        let seed = Seed::generate();
        let mine = seed.box_key();
        let (_, box_pub) = seed.public_keys();
        let sealed = seal_to_b64(&box_pub, b"eyJnew").unwrap();
        assert_eq!(unseal(&sealed, &mine).unwrap(), "eyJnew");
        let other = BoxKey::generate();
        assert!(unseal(&sealed, &other).is_err());
    }

    /// A whole node.toml (node 4) holding `token`.
    fn node_toml(token: &str) -> NodeToml {
        NodeToml {
            node_id: 4,
            seed: Seed::generate(),
            control_token: token.into(),
            control_url: None,
            admin_token_sha256: Some("ab".repeat(32)),
            admin_token_set_at: None,
            master_keys: vec!["g0:AAAA".into()],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Default::default(),
            data_dirs: vec![],
            bind: None,
            dev: Default::default(),
            iroh: Default::default(),
            tls: Default::default(),
            firewall: Default::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: Default::default(),
            native: None,
            logs: None,
        }
    }

    #[test]
    fn the_renewed_token_reaches_node_toml_and_nothing_else_changes() {
        let n = node_toml("eyJold");
        let req = persist_request("eyJnew");
        assert!(!req.id.is_empty());
        assert_eq!(
            req.control_token.as_ref().map(|t| t.expose().as_str()),
            Some("eyJnew")
        );
        assert!(!format!("{req:?}").contains("eyJnew"), "{req:?}");
        assert_eq!(
            (req.admin_token_sha256.as_ref(), req.master_keys.as_ref()),
            (None, None)
        );
        let after = NodeToml::parse(&req.apply(&n.to_toml()).unwrap()).unwrap();
        assert_eq!(after.control_token.expose(), "eyJnew");
        assert_eq!(after.admin_token_sha256, n.admin_token_sha256);
        assert_eq!((after.node_id, after.master_keys), (4, n.master_keys));
    }
}
