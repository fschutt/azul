//! Which version answers a request, while a rollout or a preview is on.
//!
//! The owner's records ([`crate::plan`]) say which share of the visitors gets a new version, and which browsers may see a
//! version before it is live. The loop of the site ([`crate::runner`]) turns that into a [`Picture`]: the versions it needs,
//! loaded, and the rules. A request takes one picture when it starts and keeps it to its end ([`crate::server::Shared`]), so
//! an answer is never cut in two versions. The rule, in this order:
//!
//! 1. A preview link (`?azp-preview=TOKEN`) whose token a grant holds gets a 302 that sets the cookie `azp-preview`.
//! 2. A request with that cookie, and a grant that has not run out, gets the version of the grant. A link or a cookie that no grant holds (now,
//!    or any more) gets a page that says so, and never the live version ([`turned_away`]): a form that is filled in there would change it.
//! 3. While a share is on (more than 0 and less than 100 percent), the bucket of the visitor decides: from 0 to 9999, the
//!    new version when the bucket is under the share times 100, the old one else. The bucket is in the cookie `azp-bucket`
//!    when the visitor sends one for this rollout. Else it is a hash of the site, the new version, the address of the
//!    connection and the `User-Agent`: a client with no cookie gets the same version every time, from every proxy of the
//!    network, and the visitors are spread evenly over many of them.
//! 4. Else the live version.
//!
//! While a site is in between (a share is on, or a grant has not run out) its answers are private to one visitor for every
//! cache: `Vary: Cookie`, and `private` in `Cache-Control`.

use std::{net::IpAddr, path::PathBuf, sync::Arc};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::text::hex;
use azul_crypto::{
    ct::ct_eq,
    hash::{self, HashRole},
};

use crate::{
    adopt::lock_adoption,
    app_database::Holds,
    http,
    limits::Limits,
    plan::{self, Mode, Plan, HASH_BYTES},
    server::{Mode as Listener, Shared},
    site::Site,
    sites::{Route, Sites},
    store::Store,
};

/// The number of buckets a visitor falls in.
pub const BUCKETS: u64 = 10_000;
/// The cookie that holds the bucket of a visitor: `BUCKET.TAG`, where the tag is the first 8 digits of the root of the new version.
pub const BUCKET_COOKIE: &str = "azp-bucket";
/// The cookie, and the parameter of a link, that hold the token of a preview.
pub const PREVIEW_COOKIE: &str = "azp-preview";
/// How long the browser keeps its bucket, in seconds: one day.
pub const BUCKET_COOKIE_SECONDS: u64 = 86_400;
/// The most characters of a token that are looked at.
const MAX_TOKEN_CHARS: usize = 64;

/// A grant whose version is loaded.
#[derive(Clone, Debug)]
pub struct Preview {
    pub token: [u8; HASH_BYTES],
    pub until: u64,
    pub site: Arc<Site>,
    /// Whether a deploy key made it and not the owner.
    pub of_key: bool,
}

/// A share of the visitors that gets `new`; the rest gets `old`.
#[derive(Clone, Debug)]
pub struct Split {
    pub new: Arc<Site>,
    pub old: Arc<Site>,
    pub percent: u8,
}

/// What a request needs to know besides the live version.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    /// The plan this picture was made from.
    pub plan: Plan,
    /// Whether every version the plan names was there and loaded. A picture that is not complete is made again.
    pub complete: bool,
    /// Whether the site is in the mode staged.
    pub staged: bool,
    /// The host of the site: a token is hashed with it.
    pub host: String,
    /// Set while a share between 1 and 99 percent is on.
    pub split: Option<Split>,
    pub previews: Vec<Preview>,
}

/// What the server knows of the visitor.
pub struct Visit<'a> {
    /// The address of the connection (never a header: a client could write any).
    pub address: Option<IpAddr>,
    pub extras: &'a http::Extras,
    /// Whether the connection is HTTPS: the cookies are `Secure` then.
    pub secure: bool,
}

/// What the server does with a request.
pub enum Chosen {
    /// An answer that is ready: the redirect of a preview link.
    Answer(http::Response),
    /// The site to answer from (`None`: no version is live), the `Set-Cookie` lines, whether the site is in between (the answer
    /// is private), and whether the site is in the mode staged with nothing released (the answer is the 503 of that state).
    Serve { site: Option<Arc<Site>>, cookies: Vec<String>, between: bool, unreleased: bool },
}

/// The value of the cookie `name` in the text of a `Cookie` header.
#[must_use]
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').filter_map(|pair| pair.trim().split_once('=')).find(|(key, _)| *key == name).map(|(_, value)| value.trim())
}

/// The first 8 digits of the root of a version: the tag of the cookie of a rollout, so a cookie of another rollout is ignored.
#[must_use]
pub fn tag_of(site: &Site) -> String {
    hex(&site.root)[..8].to_string()
}

/// The bucket of a visitor, from 0 to 9999: the first 8 bytes of a hash of the site, the version, the address and the
/// `User-Agent`, over 10,000. Nothing of the visitor is kept: the hash is computed again for every request that has no cookie.
#[must_use]
pub fn bucket_of(site_id: &[u8; 16], root: &[u8; 32], address: Option<IpAddr>, user_agent: &str) -> u16 {
    let ip: Vec<u8> = match address {
        Some(IpAddr::V4(v4)) => v4.octets().to_vec(),
        Some(IpAddr::V6(v6)) => v6.octets().to_vec(),
        None => Vec::new(),
    };
    let agent = user_agent.as_bytes();
    let lengths = [ip.len().min(255) as u8, (agent.len() >> 8) as u8, (agent.len() & 0xff) as u8];
    let parts: [&[u8]; 6] = [b"azproxy-bucket-1", &site_id[..], &root[..], &lengths, &ip, agent];
    let digest = hash::hash_parts(HashRole::Id.alg(), &parts);
    let mut first = [0u8; 8];
    for (slot, byte) in first.iter_mut().zip(&digest.bytes) {
        *slot = *byte;
    }
    u16::try_from(u64::from_be_bytes(first) % BUCKETS).unwrap_or(0)
}

/// The bucket a cookie holds for the rollout with this tag, `None` when the value is none, is of another rollout, or is too big.
fn bucket_from_cookie(value: &str, tag: &str) -> Option<u16> {
    let (number, found) = value.split_once('.')?;
    if found != tag {
        return None;
    }
    let bucket: u16 = number.parse().ok()?;
    (u64::from(bucket) < BUCKETS).then_some(bucket)
}

fn bucket_cookie(bucket: u16, tag: &str, secure: bool) -> String {
    format!("{BUCKET_COOKIE}={bucket}.{tag}; Max-Age={BUCKET_COOKIE_SECONDS}; Path=/; HttpOnly; SameSite=Lax{}", if secure { "; Secure" } else { "" })
}

/// The value of the parameter of a preview link in a query.
fn preview_parameter(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|part| part.strip_prefix("azp-preview="))
}

fn token_ok(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TOKEN_CHARS && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The grant whose token hash is the hash of `token`. The comparison runs over all grants, whatever the first one says.
fn find_grant<'a>(host: &str, active: &[&'a Preview], token: &str) -> Option<&'a Preview> {
    if !token_ok(token) {
        return None;
    }
    let want = plan::token_hash(host, token);
    let mut found = None;
    for grant in active {
        if ct_eq(&grant.token, &want) {
            found = Some(*grant);
        }
    }
    found
}

/// Whether the `Cookie` header `cookie` holds the token of a preview grant of the site that is still on at `now`.
#[must_use]
pub fn holds_preview(shared: &Shared, cookie: Option<&str>, now: u64) -> bool {
    let Some(token) = cookie.and_then(|header| cookie_value(header, PREVIEW_COOKIE)) else { return false };
    let picture = shared.picture();
    let active: Vec<&Preview> = picture.previews.iter().filter(|preview| preview.until > now).collect();
    find_grant(&picture.host, &active, token).is_some()
}

/// Whether the `Cookie` header holds the token of a preview that a deploy key made and that is still on.
#[must_use]
pub fn holds_preview_of_key(shared: &Shared, cookie: Option<&str>, now: u64) -> bool {
    let picture = shared.picture();
    let active: Vec<&Preview> = picture.previews.iter().filter(|preview| preview.until > now && preview.of_key).collect();
    !active.is_empty() && cookie.and_then(|header| cookie_value(header, PREVIEW_COOKIE)).is_some_and(|token| find_grant(&picture.host, &active, token).is_some())
}

/// The preview token of a request: the one of the link, else the one of the cookie.
fn preview_token<'a>(query: Option<&'a str>, cookie: Option<&'a str>) -> Option<&'a str> {
    preview_parameter(query).or_else(|| cookie.and_then(|header| cookie_value(header, PREVIEW_COOKIE)))
}

/// Whether the request comes with a preview link of the owner, or its cookie, that is open now. One of a deploy key does not count: a CI job
/// makes those, and it does not decide who sees a paused site.
#[must_use]
pub fn has_open_preview(shared: &Shared, query: Option<&str>, cookie: Option<&str>, now: u64) -> bool {
    let picture = shared.picture();
    let active: Vec<&Preview> = picture.previews.iter().filter(|preview| preview.until > now && !preview.of_key).collect();
    preview_token(query, cookie).is_some_and(|token| find_grant(&picture.host, &active, token).is_some())
}

/// The answer for a request with a preview link, or its cookie, that no open grant of the site has: a page that says so, and never the live
/// version, whatever the method and the path. `None` for every other request. The listener asks before anything else looks at the request, so
/// there is no way round it: the app, the files, the memory, the sign-in, the database and the sockets come after it.
#[must_use]
pub fn turned_away(head: &[u8], mode: &Listener, sites: &Sites, server_name: Option<&str>, now: u64) -> Option<http::Response> {
    // Nearly every request ends here.
    if matches!(mode, Listener::Redirect { .. }) || !head.windows(4).any(|part| part == b"azp-") {
        return None;
    }
    let line = head.split(|byte| *byte == b'\n').next().and_then(|line| std::str::from_utf8(line).ok())?;
    let (method, target) = line.trim_end().split_once(' ')?;
    let target = target.rsplit_once(' ').map_or(target, |(target, _)| target);
    let extras = http::extras(head);
    let query = target.split('#').next().and_then(|target| target.split_once('?')).map(|(_, query)| query);
    let token = preview_token(query, extras.cookie.as_deref())?;
    let text = String::from_utf8_lossy(head);
    let named = text.split('\n').skip(1).filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("host"));
    let host = named.and_then(|(_, value)| value.split(':').next()).map(|host| host.trim().to_ascii_lowercase());
    let shared = match mode {
        Listener::Tls { .. } => sites.get(server_name?)?,
        _ => match sites.route_plain(host.as_deref()) {
            Route::Site(shared) => shared,
            _ => return None,
        },
    };
    let head_only = method == "HEAD";
    let mut answer = if query.is_some_and(|query| query.split('&').any(|part| part == "azp-exit=1")) {
        http::preview_exit(mode.is_tls(), now)
    } else {
        let picture = shared.picture();
        let active: Vec<&Preview> = picture.previews.iter().filter(|preview| preview.until > now).collect();
        if find_grant(&picture.host, &active, token).is_some() {
            return None;
        }
        http::preview_unavailable(!matches!(method, "GET" | "HEAD" | "OPTIONS"), now)
    };
    answer.send_body = !head_only;
    Some(answer)
}

/// Which version answers this request, and what goes with the answer.
#[must_use]
pub fn choose(shared: &Shared, request: &http::Request, visit: &Visit<'_>, now: u64) -> Chosen {
    let live = shared.get();
    let picture = shared.picture();
    let active: Vec<&Preview> = picture.previews.iter().filter(|preview| preview.until > now).collect();
    if let Some(token) = preview_parameter(request.query.as_deref()) {
        return Chosen::Answer(match find_grant(&picture.host, &active, token) {
            Some(grant) => http::preview_redirect(request, token, grant.until, visit.secure, now),
            None => http::preview_unavailable(false, now),
        });
    }
    if let Some(token) = visit.extras.cookie.as_deref().and_then(|header| cookie_value(header, PREVIEW_COOKIE)) {
        // The listener has turned a token away that no open grant has ([`turned_away`]); whoever else asks gets no live version for it either.
        return match find_grant(&picture.host, &active, token) {
            Some(grant) => Chosen::Serve { site: Some(Arc::clone(&grant.site)), cookies: Vec::new(), between: true, unreleased: false },
            None => Chosen::Answer(http::preview_unavailable(false, now)),
        };
    }
    if let Some(split) = &picture.split {
        let tag = tag_of(&split.new);
        let held = visit.extras.cookie.as_deref().and_then(|header| cookie_value(header, BUCKET_COOKIE)).and_then(|value| bucket_from_cookie(value, &tag));
        let bucket = held.unwrap_or_else(|| bucket_of(&split.new.site_id, &split.new.root, visit.address, visit.extras.user_agent.as_deref().unwrap_or("")));
        let site = if u64::from(bucket) < u64::from(split.percent) * 100 { &split.new } else { &split.old };
        let cookies = if held.is_some() { Vec::new() } else { vec![bucket_cookie(bucket, &tag, visit.secure)] };
        return Chosen::Serve { site: Some(Arc::clone(site)), cookies, between: true, unreleased: false };
    }
    let unreleased = live.is_none() && picture.staged;
    Chosen::Serve { site: live, cookies: Vec::new(), between: !active.is_empty(), unreleased }
}

/// Writes down which preview links work from now on: `azproxy preview` gives a link out when every server says so. Without the file it says that
/// the server has not loaded it.
fn note_loaded(store: &Store, open: &[[u8; HASH_BYTES]]) {
    let text: String = open.iter().map(|token| format!("{}\n", hex(token))).collect();
    let file = store.loaded_previews_file();
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
        let _ = azdrive_cli::tools::perm::write_file(&file, text.as_bytes(), 0o600, true);
    }
}

/// How many of the grants of `plan` that are on at `now` the running proxy has loaded ([`note_loaded`]).
#[must_use]
pub fn loaded_previews(store: &Store, plan: &Plan, now: u64) -> usize {
    let text = std::fs::read_to_string(store.loaded_previews_file()).unwrap_or_default();
    plan.grants.iter().filter(|grant| grant.until > now && text.lines().any(|line| line == hex(&grant.token))).count()
}

/// Loads the version with this root from the folder of the site.
fn load_root(store: &Store, limits: &Limits, root: &[u8; 32], body_budget: Option<u64>) -> Option<Arc<Site>> {
    let dir = store.version_dir(root)?;
    let loaded = match body_budget {
        Some(budget) => Site::load_with_budget(&dir, budget),
        None => Site::load_with(&dir, Some(limits)),
    };
    loaded.ok().map(Arc::new)
}

/// Makes `site` the live version: `state/current` names it, under the lock of the adoption, and the listener answers from it.
fn make_live(store: &Store, shared: &Shared, site: &Arc<Site>) -> Result<(), Failure> {
    let name = site.dir().file_name().map(|name| name.to_string_lossy().to_string()).ok_or_else(|| Failure::config("version-folder", "a version has no folder name"))?;
    // Both have to say it: while a version is held back, `state/current` may name that one, and it would go live after all.
    let named = store.current().ok().flatten().is_some_and(|dir| dir.file_name().is_some_and(|have| have.to_string_lossy() == name));
    if named && shared.get().is_some_and(|live| live.root == site.root) {
        return Ok(());
    }
    let lock = lock_adoption(store)?;
    store.set_current(&name)?;
    drop(lock);
    shared.set_arc(Arc::clone(site));
    Ok(())
}

fn waiting_note(missing: &[[u8; 32]]) -> String {
    let roots: Vec<String> = missing.iter().map(|root| hex(root)[..16].to_string()).collect();
    format!("the plan names {} that this proxy does not have yet (root {}): it keeps serving what it served until they are here and verified", if missing.len() == 1 { "a version" } else { "versions" }, roots.join(", "))
}

/// One look at the plan of a site: loads the versions it names and makes the picture the listener uses. At 100 percent the
/// new version becomes the live one, at 0 percent the old one; in between the old one is live and a share of the visitors
/// gets the new one. A version that is not on the disk yet (it has not arrived, or it is not verified) leaves everything as it
/// was. Gives a sentence while something waits or cannot be applied, `None` when all is in place.
pub fn take(store: &Store, limits: &Limits, shared: &Shared) -> Option<String> {
    take_with_memory(store, limits, shared, None)
}

/// Puts the previews of the deploy keys behind what the owner wants, as far as there is memory: they never keep a plan of his from being
/// applied. Gives their tokens.
fn add_previews_of_keys(store: &Store, limits: &Limits, plan: &mut Plan) -> Vec<[u8; HASH_BYTES]> {
    let grants = crate::deploykey::take::grants(store);
    if grants.is_empty() {
        return Vec::new();
    }
    let host = store.site_name().unwrap_or_default();
    let proxy = Store::new(store.proxy_root());
    let pinned = crate::memory::PinnedList::load(&proxy).unwrap_or_default();
    let is_pinned = pinned.contains(&host);
    let needs = |dir: PathBuf| {
        let (index, bodies) = crate::memory::measure_version_memory(&dir);
        if is_pinned { index.saturating_add(bodies) } else { index }
    };
    let all = if is_pinned { limits.pin_budget_bytes().saturating_sub(crate::memory::other_pinned_bytes(&proxy, &pinned, Some(&host))) } else { limits.site_memory_bytes() };
    let live = store.current().ok().flatten();
    let own = plan.roots().iter().filter_map(|root| store.version_dir(root)).filter(|dir| Some(dir) != live.as_ref()).chain(live.clone()).fold(0u64, |sum, dir| sum.saturating_add(needs(dir)));
    let mut room = all.saturating_sub(own);
    let mut tokens = Vec::new();
    for grant in grants {
        let more = if plan.names(&grant.root) { 0 } else { store.version_dir(&grant.root).map_or(u64::MAX, needs) };
        if more <= room {
            room -= more;
            tokens.push(grant.token);
            plan.grants.push(grant);
        }
    }
    tokens
}

/// [`take`], enforcing the pinned memory budget for pinned sites and coordinating with `memory` when present.
pub fn take_with_memory(store: &Store, limits: &Limits, shared: &Shared, memory: Option<&crate::memory::MemoryPool>) -> Option<String> {
    let mut plan = match Plan::load(store) {
        Ok(plan) => plan,
        Err(failure) => return Some(format!("the plan of this site is damaged and is not applied: {}", failure.message)),
    };
    let of_keys = add_previews_of_keys(store, limits, &mut plan);
    let before = shared.picture();
    if before.complete && before.plan == plan {
        return None;
    }
    let host = store.site_name().unwrap_or_default();
    let proxy = Store::new(store.proxy_root());
    let pinned_list = crate::memory::PinnedList::load(&proxy).unwrap_or_default();
    let is_pinned = pinned_list.contains(&host);
    let other_pinned = if is_pinned {
        crate::memory::other_pinned_bytes(&proxy, &pinned_list, Some(&host))
    } else {
        0
    };
    let pin_room = limits.pin_budget_bytes().saturating_sub(other_pinned);
    // Versions that are loaded already are not loaded again.
    let mut pool: Vec<Arc<Site>> = Vec::new();
    if let Some(split) = &before.split {
        pool.push(Arc::clone(&split.new));
        pool.push(Arc::clone(&split.old));
    }
    for preview in &before.previews {
        pool.push(Arc::clone(&preview.site));
    }
    if let Some(live) = shared.get() {
        pool.push(live);
    }
    if let Some((next, _)) = shared.kept.next() {
        pool.push(next);
    }
    let mut loaded: Vec<Arc<Site>> = Vec::new();
    let mut missing: Vec<[u8; 32]> = Vec::new();
    for root in plan.roots() {
        match pool.iter().find(|site| site.root == root).cloned().or_else(|| {
            let dir = store.version_dir(&root)?;
            let body_budget = if is_pinned {
                let (idx, _) = crate::memory::measure_version_memory(&dir);
                Some(pin_room.saturating_sub(idx))
            } else {
                memory.map(|m| {
                    m.budget_for_site(&host, false, crate::memory::measure_version_memory(&dir), limits)
                })
            };
            load_root(store, limits, &root, body_budget)
        }) {
            Some(site) => loaded.push(site),
            None => missing.push(root),
        }
    }
    let total: u64 = loaded.iter().map(|site| site.memory_bytes()).sum();
    if is_pinned {
        let total_with_bodies: u64 = loaded.iter().map(|site| site.memory_bytes().saturating_add(site.pinned_bytes())).sum();
        if other_pinned.saturating_add(total_with_bodies) > limits.pin_budget_bytes() {
            return Some(format!("{}; the plan is not applied", crate::memory::pin_budget_error(limits, total_with_bodies, other_pinned).message));
        }
    } else if total > limits.site_memory_bytes() {
        return Some(format!(
            "the versions the plan names hold {total} bytes together and a site has {} (memory-mb={} shared by sites={}): raise memory-mb, or lower sites; the plan is not applied",
            limits.site_memory_bytes(),
            limits.memory_mb,
            limits.sites
        ));
    }
    let find = |root: &[u8; 32]| loaded.iter().find(|site| &site.root == root).cloned();
    let mut split: Option<Split> = None;
    let mut live: Option<Arc<Site>> = None;
    if let Some(rollout) = &plan.rollout {
        let new = find(&rollout.new);
        let old = rollout.old.and_then(|old| find(&old));
        match (rollout.percent, new, old) {
            (100, Some(new), _) => live = Some(new),
            (0, _, Some(old)) => live = Some(old),
            (percent, Some(new), Some(old)) => {
                live = Some(Arc::clone(&old));
                split = Some(Split { new, old, percent });
            }
            _ => return Some(waiting_note(&missing)),
        }
    }
    // A record can come before its version, so what [`crate::control`] asks is asked again here: of both versions of a share, because this server may
    // never have had the one for the rest of the visitors.
    let is_new_here = |site: &&Arc<Site>| shared.get().is_none_or(|have| have.root != site.root);
    for site in split.iter().map(|split| &split.new).chain(&live).filter(is_new_here) {
        match crate::app_database::holds(store, site.meta.as_deref()) {
            Holds::Nothing => {}
            holds @ Holds::NoAddress { .. } => return Some(format!("version {} is not live: {holds}", site.version)),
        }
    }
    if let Some(site) = &live {
        let is_back = plan.rollout.as_ref().is_some_and(|rollout| rollout.percent == 0);
        if !shared.kept.may_go_live(site, shared.get().as_ref(), crate::runner_says::has_runner(store), is_back) {
            return Some(format!("version {} goes live when its {}", site.version, if is_back { "app runs" } else { "pages are made" }));
        }
        if let Err(failure) = make_live(store, shared, site) {
            return Some(format!("the rollout cannot make version {} live: {}", site.version, failure.message));
        }
    }
    let previews: Vec<Preview> = plan.grants.iter().filter_map(|grant| find(&grant.root).map(|site| Preview { token: grant.token, until: grant.until, site, of_key: of_keys.contains(&grant.token) })).collect();
    let complete = missing.is_empty();
    // Before the first visitor gets the new version: from here on the two are compared.
    match (&split, &plan.rollout) {
        (Some(split), Some(rollout)) => {
            let start = split.new.meta.as_ref().and_then(|meta| meta.run.as_ref()).map(|run| run.limits.start_seconds);
            shared.traffic.judge([split.new.version, split.old.version], rollout.issued, start);
        }
        _ => shared.traffic.judge_nobody(),
    }
    let open: Vec<[u8; HASH_BYTES]> = previews.iter().map(|preview| preview.token).collect();
    shared.set_picture(Picture { plan: plan.clone(), complete, staged: plan.mode == Mode::Staged, host, split, previews });
    note_loaded(store, &open);
    if complete {
        None
    } else {
        Some(waiting_note(&missing))
    }
}

#[cfg(test)]
#[path = "rollout_test.rs"]
mod tests;
