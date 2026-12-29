//! Links to files of an encrypted drive that last longer than a signed address may (seven days).
//!
//! ```text
//!   POST /v1/drives/{id}/links {"key", "list", "ends"}          201 {"ticket", "pass_key", "ends"}
//!   GET  /l/{ticket}                                            {"list", "secs"}
//!   POST /l/{ticket}/objects {"objects": [[key, pass], ...]}    {"addresses": [...], "secs"}
//! ```
//!
//! A device of the drive makes a key that only reads (`POST .../keys`), seals the list of the link's files with a key
//! this server never sees, and asks for a TICKET. The ticket stands in the link: it names the drive, the key, the list
//! and the end, has a mark of the device that made it (no name: whoever has the link could read one), and carries a MAC
//! of the token master. This server keeps nothing for it. The key's row is the state: it is signed, it has an end, and
//! Stop (`DELETE .../keys/{key}`), a lockdown and a ban revoke it, which ends the link. So does the removal of the
//! device that made it, except that addresses which were signed before go on to their end, a quarter of an hour at most:
//! this server does not know which keys were that device's. A ticket is good as long as this server holds the generation of the master that made it, also
//! when that one no longer counts for rows: a year is longer than a master counts, and the key's row, which a rotation
//! signs again, still needs one that counts.
//!
//! Whoever opens the link asks here for signed addresses of a quarter of an hour. The one of the list needs the ticket
//! only. For an object he needs its PASS too, a MAC of the object's name that the device made with `pass_key` and wrote
//! into the sealed list. So a link gives the sealed bytes of its own files and of nothing else: without it a device that
//! was removed, with an old index and an old key of the drive, could fetch what it likes through any link of the drive.
//! `pass_key` is told to any device that asks for the same link again, and is another one for each device: what a
//! device has kept ends with its removal.
//!
//! What it does not hold against: whoever can write the control database can take the end off a key that was stopped,
//! and its link works again until the end in its ticket.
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
use azlin_proto::outcome::{Classified, Failure};
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};
use azlin_proto::{args, b64url, b64url_decode, ct_eq, hmac_sha256, rowsig, sigv4, Secret};
use serde_json::{json, Value as J};

use crate::drives::{self, Drive};
use crate::{db_err, ApiResult, Request, Response, Service};

/// How long a signed address works.
pub const ADDRESS_LIFE: Secs = Secs::new(900);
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
    /// The mark of the sign-in of the device that made it ([`mark_of`]).
    maker: String,
}

/// What the MACs of this module are made with: a key of its own from the token master.
fn mac_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin token master links v1", master.key.expose())
}

/// The mark of the device with the sign-in `family` in the tickets it makes for `drive`: a MAC, which says nothing to whoever has the
/// link. Of the sign-in and not of the name: a name can be given again after a removal, and two devices can have one.
fn mark_of(master: &MasterKey, drive: &str, family: &str) -> String {
    b64url(&hmac_sha256(&mac_key(master), format!("maker {drive} {family}").as_bytes())[..PASS_LEN])
}

/// The member the addresses of the link with the key `key` are signed for: what Stop revokes too.
pub(crate) fn member_of(key: &str) -> String {
    format!("{LINK_MEMBER_PREFIX}{key}")
}

/// Whether the device that made a link is still one of the drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
enum Maker {
    Here,
    /// Removed, or its sign-in was revoked.
    Gone,
}

impl Ticket {
    fn text(&self) -> String {
        format!("{}.{}.{}.{}.{}", self.drive, self.key, self.list, self.ends, self.maker)
    }

    fn mac(&self, master: &MasterKey) -> [u8; 32] {
        hmac_sha256(&mac_key(master), format!("ticket {}", self.text()).as_bytes())
    }

    /// The ticket as it stands in a link.
    fn sealed(&self, master: &MasterKey) -> String {
        format!("{}.{}", self.text(), b64url(&self.mac(master)))
    }

    /// The key of the passes of this link.
    fn pass_key(&self, master: &MasterKey) -> Secret<[u8; 32]> {
        Secret::new(hmac_sha256(&mac_key(master), format!("passes {}", self.text()).as_bytes()))
    }

    /// The ticket `text` with the master that made it; none when none of `masters` did.
    fn proven<'m>(text: &str, masters: &'m [MasterKey]) -> Option<(Ticket, &'m MasterKey)> {
        if text.len() > TICKET_MAX {
            return None;
        }
        let mut parts = text.split('.');
        let mut part = || parts.next().filter(|p| !p.is_empty());
        let (drive, key, list, ends, maker, mac) = (part()?, part()?, part()?, part()?, part()?, part()?);
        if parts.next().is_some() {
            return None;
        }
        let ticket = Ticket {
            drive: drive.into(),
            key: key.into(),
            list: list.into(),
            ends: ends.parse().ok()?,
            maker: maker.into(),
        };
        let mac = b64url_decode(mac)?;
        let master = masters.iter().find(|m| ct_eq(&ticket.mac(m), &mac))?;
        // The number may be written in more than one way, and only one of them was sealed.
        (ticket.sealed(master) == text).then_some((ticket, master))
    }

    /// What became of the device that made the ticket, which `master` proved.
    async fn maker<H: HttpPost>(
        &self,
        svc: &Service<H>,
        master: &MasterKey,
        now: UnixSecs<WorkerClock>,
    ) -> Result<Maker, Response> {
        let members = drives::members(svc, &self.drive, now.get()).await?;
        let mut live = members.iter().filter(|m| m.is_live()).flat_map(|m| &m.live_families);
        let made = live.find(|family| ct_eq(mark_of(master, &self.drive, family).as_bytes(), self.maker.as_bytes()));
        Ok(made.map_or(Maker::Gone, |_| Maker::Here))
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
    now: UnixSecs<WorkerClock>,
) -> Result<Option<(String, i64)>, Response> {
    let now = now.get();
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
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let bad = |why: &str| Response::error(400, "bad_request", why);
    let drive = drives::load_drive(svc, id).await?;
    let (family, member) = drives::authenticate(svc, id, req, now.get()).await?;
    drives::not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    let body = req.json();
    let text = |name: &str| body.get(name).and_then(J::as_str).unwrap_or_default().to_string();
    let (key, list) = (text("key"), text("list"));
    if !is_list_id(&list) {
        return Err(bad("list: the id of the sealed list, 32 hex digits"));
    }
    let ends = body.get("ends").and_then(J::as_i64).filter(|ends| *ends > now.get());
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
    let maker = mark_of(&master, &drive.id, &family);
    let ticket = Ticket { drive: drive.id, key, list, ends, maker };
    Ok(Response::json(
        201,
        json!({
            "ticket": ticket.sealed(&master),
            "pass_key": b64url(ticket.pass_key(&master).expose()),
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
    match r.failure() {
        Failure::NoAnswer => r,
        Failure::Rejected | Failure::Denied | Failure::Busy | Failure::NotSent => gone(),
    }
}

/// An open link: what signs its addresses.
struct Open {
    ticket: Ticket,
    pass_key: Secret<[u8; 32]>,
    drive: Drive,
    endpoint: String,
    credentials: creds::Credentials,
    now: UnixSecs<WorkerClock>,
}

impl Open {
    /// The link of `ticket`, when it is good now.
    async fn of<H: HttpPost>(
        svc: &Service<H>,
        ticket: &str,
        now: UnixSecs<WorkerClock>,
    ) -> Result<Open, Response> {
        // Every generation this server holds, and no question to the database before the MAC is right.
        let masters = svc.config().masters();
        let (ticket, master) = Ticket::proven(ticket, &masters).ok_or_else(gone)?;
        let pass_key = ticket.pass_key(master);
        if ticket.ends <= now.get() {
            return Err(gone());
        }
        let drive = drives::load_drive(svc, &ticket.drive).await?;
        if drive_bucket(&drive.id).as_deref() != Some(drive.bucket.as_str()) {
            crate::log_err(&format!("drive {}: its row names another bucket than its own; refused", drive.id));
            return Err(gone());
        }
        crate::archive::not_locked(&drive)?;
        // From the ban on, also in its grace: the storage refuses every signed address of the drive then.
        if drive.ban.is_some() {
            return Err(gone());
        }
        let key = live_key(svc, &drive.bucket, &ticket.key, now).await?;
        if !key.is_some_and(|(perms, _)| perms == Perms::Ro.as_str()) {
            return Err(gone());
        }
        match ticket.maker(svc, master, now).await? {
            Maker::Here => {}
            Maker::Gone => return Err(gone()),
        }
        let block = drives::verified_block(svc, drive.block_id, now.get()).await?;
        let principal = creds::new_principal(
            drive.block_id as u32,
            now.get(),
            &drive.id,
            &drive.bucket,
            Perms::Ro,
            None,
            Some(member_of(&ticket.key)),
        );
        let credentials = svc.current_master().await?.issue(principal);
        Ok(Open { ticket, pass_key, drive, endpoint: block.endpoint, credentials, now })
    }

    /// How long the addresses made now work: not longer than the link. The page is told this and no time of day, because
    /// the clock of whoever opens the link may be wrong.
    fn life(&self) -> Secs {
        let left = UnixSecs::new(self.ticket.ends).since(self.now).unwrap_or(ADDRESS_LIFE);
        left.clamp(Secs::new(1), ADDRESS_LIFE)
    }

    /// A signed address of `object`, whose name needs no encoding.
    fn address(&self, object: &str) -> String {
        let date = azlin_proto::time::amz_date(self.now.get());
        let params = sigv4::SigningParams {
            access_key_id: &self.credentials.access_key_id,
            secret_access_key: self.credentials.secret_access_key.expose(),
            region: "us-east-1",
            service: "s3",
            amz_date: &date,
        };
        sigv4::presign(
            &params,
            "GET",
            self.endpoint.trim_end_matches('/'),
            &format!("/{}/{object}", self.drive.bucket),
            Vec::new(),
            u32::try_from(self.life().get()).unwrap_or(1),
            Some(self.credentials.session_token.expose()),
        )
    }
}

/// `GET /l/{ticket}`: where the sealed list of the link is.
pub async fn open<H: HttpPost>(
    svc: &Service<H>,
    ticket: &str,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let open = Open::of(svc, ticket, now).await.map_err(hushed)?;
    let list = open.address(&open.ticket.list_object());
    Ok(Response::json(200, json!({ "list": list, "secs": open.life().get() })))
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
    let open = Open::of(svc, ticket, now).await.map_err(hushed)?;
    let mut addresses = Vec::with_capacity(asked.len());
    for one in asked {
        let part = |at: usize| one.get(at).and_then(J::as_str).unwrap_or_default();
        let (object, pass) = (part(0), b64url_decode(part(1)).unwrap_or_default());
        if !is_object(object) || !ct_eq(&pass_of(open.pass_key.expose(), object), &pass) {
            return Err(gone());
        }
        addresses.push(open.address(object));
    }
    Ok(Response::json(200, json!({ "addresses": addresses, "secs": open.life().get() })))
}

/// Lets a page of any host read an answer under `/l/`.
pub fn let_read(r: &mut Response) {
    r.headers.push(("access-control-allow-origin".into(), "*".into()));
}

#[cfg(test)]
#[path = "tests/link_tests.rs"]
mod link_tests;
