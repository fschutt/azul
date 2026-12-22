//! Links to files of an encrypted drive that last longer than a signed address may (seven days).
//!
//! ```text
//!   POST /v1/drives/{id}/links {"key", "list", "ends"}          201 {"ticket", "pass_key", "ends"}
//!   GET  /l/{ticket}                                            {"list", "until"}
//!   POST /l/{ticket}/objects {"objects": [[key, pass], ...]}    {"addresses": [...], "until"}
//! ```
//!
//! A device of the drive makes a key that only reads (`POST .../keys`), seals the list of the link's files with a key
//! this server never sees, and asks for a TICKET. The ticket stands in the link: it names the drive, the key, the list
//! and the end, and carries a MAC of the token master. This server keeps nothing for it. The key's row is the state: it
//! is signed, it has an end, and Stop (`DELETE .../keys/{key}`) and a lockdown revoke it, which ends the link.
//!
//! Whoever opens the link asks here for signed addresses of a quarter of an hour. The one of the list needs the ticket
//! only. For an object he needs its PASS too, a MAC of the object's name that the device made with `pass_key` and wrote
//! into the sealed list. So a link gives the sealed bytes of its own files and of nothing else: without it a device that
//! was removed, with an old index and an old key of the drive, could fetch what it likes through any link of the drive.
//!
//! What this server learns: that a link of the drive is opened, and which sealed objects are fetched. No name, no key.
//! What it refuses under `/l/` it refuses with one answer, 404 `no_such_link`: a ticket that was made up, one that is
//! over, one whose key is gone and a pass that is wrong look the same.
//!
//! The answers under `/l/` may be read by a page of any host, as those of the storage to a signed address may: the
//! ticket is the permission, and there is no cookie.

use azlin_proto::control::drive_bucket;
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::HttpPost;
use azlin_proto::master::{access_key_message, AccessKeyFields, MasterKey};
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{args, b64url, b64url_decode, ct_eq, hmac_sha256, rowsig, sigv4};
use serde_json::{json, Value as J};

use crate::drives::{self, Drive};
use crate::{db_err, ApiResult, Request, Response, Service};

/// How long a signed address works.
pub const ADDRESS_SECS: u32 = 900;
/// The most objects of one request.
pub const OBJECTS_MAX: usize = 500;
/// The longest ticket that is looked at.
const TICKET_MAX: usize = 512;
/// The longest name of an object.
const OBJECT_MAX: usize = 256;
/// The bytes of a pass: 128 bits.
const PASS_LEN: usize = 16;
/// The member the addresses are signed for, with the id of the link's key behind it.
const LINK_MEMBER_PREFIX: &str = "link:";

/// What a link names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ticket {
    drive: String,
    /// The access key of the link.
    key: String,
    /// The id of the sealed list: 32 hex digits.
    list: String,
    /// When the link ends, in seconds since 1970.
    ends: i64,
}

/// What the MACs of this module are made with: a key of its own from the token master.
fn mac_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin token master links v1", master.key.expose())
}

impl Ticket {
    fn text(&self) -> String {
        format!("{}.{}.{}.{}", self.drive, self.key, self.list, self.ends)
    }

    fn mac(&self, master: &MasterKey) -> [u8; 32] {
        hmac_sha256(&mac_key(master), format!("ticket {}", self.text()).as_bytes())
    }

    /// The ticket as it stands in a link.
    fn sealed(&self, master: &MasterKey) -> String {
        format!("{}.{}", self.text(), b64url(&self.mac(master)))
    }

    /// The key of the passes of this link.
    fn pass_key(&self, master: &MasterKey) -> [u8; 32] {
        hmac_sha256(&mac_key(master), format!("passes {}", self.text()).as_bytes())
    }

    /// The ticket `text` with the master that made it; none when none of `masters` did.
    fn proven<'m>(text: &str, masters: &'m [MasterKey]) -> Option<(Ticket, &'m MasterKey)> {
        if text.len() > TICKET_MAX {
            return None;
        }
        let mut parts = text.split('.');
        let mut part = || parts.next().filter(|p| !p.is_empty());
        let (drive, key, list, ends, mac) = (part()?, part()?, part()?, part()?, part()?);
        if parts.next().is_some() {
            return None;
        }
        let ticket = Ticket {
            drive: drive.into(),
            key: key.into(),
            list: list.into(),
            ends: ends.parse().ok()?,
        };
        let mac = b64url_decode(mac)?;
        let master = masters.iter().find(|m| ct_eq(&ticket.mac(m), &mac))?;
        // The number may be written in more than one way, and only one of them was sealed.
        (ticket.sealed(master) == text).then_some((ticket, master))
    }

    /// The object the sealed list is.
    fn list_object(&self) -> String {
        format!(".azlin/shares/{}.azs", self.list)
    }
}

/// The pass of `object` for the link whose passes are made with `key`: what a device computes too
/// (azul's libs/cloud-kit, `page_links`).
fn pass_of(key: &[u8; 32], object: &str) -> [u8; PASS_LEN] {
    let mut pass = [0u8; PASS_LEN];
    pass.copy_from_slice(&hmac_sha256(key, object.as_bytes())[..PASS_LEN]);
    pass
}

/// 32 hex digits, lower case: the id of a list.
fn is_list_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `object` can be the name of a sealed object of a drive: a plain path below `data/`, which needs no encoding
/// in an address.
fn is_object(object: &str) -> bool {
    object.len() <= OBJECT_MAX
        && object.starts_with("data/")
        && object.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && object.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
}

/// The key `key` of the drive as its row says now: its right and its end. None when there is no such key, when it is
/// revoked or over, or when no master of this server signed its row.
async fn live_key<H: HttpPost>(
    svc: &Service<H>,
    bucket: &str,
    key: &str,
    now: i64,
) -> Result<Option<(String, i64)>, Response> {
    let sql = "select id, bucket, perms, created_at, expires_at, secret_sealed, sig from access_keys where id = ? and bucket = ? and revoked_at is null and expires_at > ?";
    let rows = svc
        .dbs
        .ctl
        .query(sql, args![key, bucket, now])
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else { return Ok(None) };
    let (perms, sealed, expires_at) = (r.str("perms"), r.str("secret_sealed"), r.i64("expires_at"));
    let fields = AccessKeyFields {
        id: key,
        bucket,
        perms: &perms,
        created_at: r.i64("created_at"),
        expires_at,
        secret_sealed: &sealed,
    };
    // none: a database from before generations, where the nodes take every row too
    if let Some(masters) = svc.signers(now).await? {
        if !rowsig::signed_by_any(&masters, &access_key_message(&fields), r.opt_str("sig").as_deref()) {
            crate::log_err(&format!("access key {key}: its row carries no signature of a master this server holds"));
            return Ok(None);
        }
    }
    Ok(Some((perms, expires_at)))
}

/// `POST /v1/drives/{id}/links`: the ticket of a link, for a proven device of the drive.
pub async fn create<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let bad = |why: &str| Response::error(400, "bad_request", why);
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    let body = req.json();
    let text = |name: &str| body.get(name).and_then(J::as_str).unwrap_or_default().to_string();
    let (key, list) = (text("key"), text("list"));
    if !is_list_id(&list) {
        return Err(bad("list: the id of the sealed list, 32 hex digits"));
    }
    let ends = body.get("ends").and_then(J::as_i64).filter(|ends| *ends > now);
    let ends = ends.ok_or_else(|| bad("ends: when the link ends, in seconds since 1970"))?;
    let Some((perms, expires_at)) = live_key(svc, &drive.bucket, &key, now).await? else {
        return Err(Response::error(404, "no_such_key", "unknown key"));
    };
    if perms != Perms::Ro.as_str() {
        return Err(bad("key: a link has a key that only reads (perms ro)"));
    }
    if ends > expires_at {
        return Err(bad("ends: the link's key ends before it"));
    }
    let master = svc.current_master().await?;
    let ticket = Ticket { drive: drive.id, key, list, ends };
    Ok(Response::json(
        201,
        json!({
            "ticket": ticket.sealed(&master),
            "pass_key": b64url(&ticket.pass_key(&master)),
            "ends": azlin_proto::time::rfc3339(ends),
        }),
    ))
}

/// The one refusal of everything under `/l/`.
fn gone() -> Response {
    Response::error(404, "no_such_link", "this link opens nothing: it is over, or it is none")
}

/// A refusal as whoever opens a link hears it: the reason stays here. A failure of this server stays one: the page asks
/// again.
fn hushed(r: Response) -> Response {
    if r.status >= 500 {
        r
    } else {
        gone()
    }
}

/// An open link: what signs its addresses.
struct Open {
    ticket: Ticket,
    pass_key: [u8; 32],
    drive: Drive,
    endpoint: String,
    credentials: creds::Credentials,
    now: i64,
}

impl Open {
    /// The link of `ticket`, when it is good now.
    async fn of<H: HttpPost>(svc: &Service<H>, ticket: &str, now: i64) -> Result<Open, Response> {
        let masters = svc.verifying_masters(now).await?;
        let (ticket, master) = Ticket::proven(ticket, &masters).ok_or_else(gone)?;
        let pass_key = ticket.pass_key(master);
        if ticket.ends <= now {
            return Err(gone());
        }
        let drive = drives::load_drive(svc, &ticket.drive).await?;
        if drive_bucket(&drive.id).as_deref() != Some(drive.bucket.as_str()) {
            crate::log_err(&format!("drive {}: its row names another bucket than its own; refused", drive.id));
            return Err(gone());
        }
        crate::archive::not_locked(&drive)?;
        if drive.ban.as_ref().is_some_and(|ban| ban.locked(now)) {
            return Err(gone());
        }
        let key = live_key(svc, &drive.bucket, &ticket.key, now).await?;
        if !key.is_some_and(|(perms, _)| perms == Perms::Ro.as_str()) {
            return Err(gone());
        }
        let block = drives::verified_block(svc, drive.block_id, now).await?;
        let member = format!("{LINK_MEMBER_PREFIX}{}", ticket.key);
        let principal = creds::new_principal(
            drive.block_id as u32,
            now,
            &drive.id,
            &drive.bucket,
            Perms::Ro,
            None,
            Some(member),
        );
        let credentials = svc.current_master().await?.issue(principal);
        Ok(Open { ticket, pass_key, drive, endpoint: block.endpoint, credentials, now })
    }

    /// When the addresses made now end: with the link at the latest.
    fn until(&self) -> i64 {
        self.ticket.ends.min(self.now + i64::from(ADDRESS_SECS))
    }

    /// A signed address of `object`, whose name needs no encoding.
    fn address(&self, object: &str) -> String {
        let date = azlin_proto::time::amz_date(self.now);
        let params = sigv4::SigningParams {
            access_key_id: &self.credentials.access_key_id,
            secret_access_key: self.credentials.secret_access_key.expose(),
            region: "us-east-1",
            service: "s3",
            amz_date: &date,
        };
        let secs = u32::try_from(self.until() - self.now).unwrap_or(1).max(1);
        sigv4::presign(
            &params,
            "GET",
            self.endpoint.trim_end_matches('/'),
            &format!("/{}/{object}", self.drive.bucket),
            Vec::new(),
            secs,
            Some(self.credentials.session_token.expose()),
        )
    }

    fn until_text(&self) -> String {
        azlin_proto::time::rfc3339(self.until())
    }
}

/// `GET /l/{ticket}`: where the sealed list of the link is.
pub async fn open<H: HttpPost>(
    svc: &Service<H>,
    ticket: &str,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let open = Open::of(svc, ticket, now.get()).await.map_err(hushed)?;
    let list = open.address(&open.ticket.list_object());
    Ok(Response::json(200, json!({ "list": list, "until": open.until_text() })))
}

/// `POST /l/{ticket}/objects`: where the sealed objects of the link are, in the order they were asked for. One wrong
/// pass refuses them all.
pub async fn objects<H: HttpPost>(
    svc: &Service<H>,
    ticket: &str,
    req: &Request,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let body = req.json();
    let asked = body.get("objects").and_then(J::as_array).filter(|a| !a.is_empty() && a.len() <= OBJECTS_MAX);
    let asked = asked.ok_or_else(gone)?;
    let open = Open::of(svc, ticket, now.get()).await.map_err(hushed)?;
    let mut addresses = Vec::with_capacity(asked.len());
    for one in asked {
        let part = |at: usize| one.get(at).and_then(J::as_str).unwrap_or_default();
        let (object, pass) = (part(0), b64url_decode(part(1)).unwrap_or_default());
        if !is_object(object) || !ct_eq(&pass_of(&open.pass_key, object), &pass) {
            return Err(gone());
        }
        addresses.push(open.address(object));
    }
    Ok(Response::json(200, json!({ "addresses": addresses, "until": open.until_text() })))
}

/// Lets a page of any host read an answer under `/l/`.
pub fn let_read(r: &mut Response) {
    r.headers.push(("access-control-allow-origin".into(), "*".into()));
}

#[cfg(test)]
#[path = "tests/link_tests.rs"]
mod link_tests;
