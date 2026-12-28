//! The lines of a domain whose names are kept at Cloudflare or at one of the companies of
//! `providers`: the app writes them with a key the user pastes. The key is checked first (the key
//! works, the domain is in the account), then the lines are added. A line of the user's own that is
//! in the way is left alone unless the user says to replace it.
//!
//! A pasted key is in the field and in the one job that uses it, and nowhere else. For Cloudflare the field may stay empty: the
//! job takes the token that is saved for the zone (`ws_zone`, `ws_connect`). A key is not in `workspace.json`, not in a log, not on
//! a command line. The client, the plan and the writing are the core crate's (`cloudflare`, `providers`, `dns_writer`). This file
//! holds what the page knows and draws it.

use std::sync::Arc;

use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_crypto::{
    scoped::{Scoped, Typed},
    SecretText,
};
use azworkspace_core::{
    checks::Level,
    cloudflare::{Cloudflare, Endpoints, Zone},
    dns_writer::{CloudflareWriter, DnsWriter, Wanted, WriteReport},
    limits::Limits,
    presets::{self, Api, DnsHost, Preset},
    providers::{self, ProviderId, ProviderWriter, SavedKey, Site},
    stalwart_plan::Secret,
    timing::SystemPace,
    words::Words,
};

use azul_storage::{keyring::KeyringStore, transport::Transport};

use crate::{
    ws::{DomainView, Field, Sheet, Ws},
    ws_actions::{current_domain, Act},
    ws_commands::{again, page_bar, BUSY},
    ws_connect::pasted_fields,
    ws_look::{self, button, controls, dot, heading, muted, plain, secret_field},
    ws_zone::{self, LoadEnd},
};

/// Where the lines of one domain stand at the company that keeps its names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cf {
    /// Nothing asked yet.
    #[default]
    Idle,
    /// The key works and the domain is in the account at Cloudflare.
    Ready { zone: String, account: String },
    /// The key works at another company, and the domain is in its account (none of them says its name).
    ReadyAt { company: ProviderId },
    /// The lines were written.
    Done(Box<WriteReport>),
    /// Why the last call did not work, in words.
    Problem(Words),
}

/// Whether the key that a write would take now was checked. What stands on the card ([`Cf`]) is about the last call and stays there when
/// the key changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyCheck {
    /// It was not, or another key took its place.
    #[default]
    Open,
    /// It works.
    Good,
}

/// How often this window saved or removed a token in the keychain. A check of the saved token is about the one that was there then.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SavedTokens(u64);

/// The longest a key may be: Cloudflare's are 40 characters.
const KEY_MAX: usize = 256;

/// A company the app writes the lines of a domain at, with a key of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Company {
    Cloudflare,
    Other(ProviderId),
}

impl Company {
    /// The company of a preset the card is drawn for ([`native_preset`]).
    fn of(preset: &Preset) -> Company {
        ProviderId::from_slug(preset.id).map_or(Company::Cloudflare, Company::Other)
    }

    fn name(self) -> &'static str {
        match self {
            Company::Cloudflare => "Cloudflare",
            Company::Other(id) => id.name(),
        }
    }
}

/// What a key is pasted for: one domain at one company. It is sent for nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyFor {
    pub(crate) domain: String,
    pub(crate) company: Company,
}

/// What stands in the field drawn for `owner`, as the key for it.
pub(crate) fn pasted(owner: &KeyFor, text: &str) -> Option<Scoped<KeyFor>> {
    (!text.is_empty()).then(|| Scoped::new(owner.clone(), SecretText::new(text)))
}

/// The company that keeps the names of `domain` and takes a key; `None` when none of them does, or it is not known.
pub(crate) fn company_of(ws: &Ws, domain: &str) -> Option<Company> {
    ws.domain_view_of(domain).and_then(|view| native_preset(ws, view)).map(Company::of)
}

/// Opens `domain`, or the list. A key that was pasted for another domain leaves the field.
pub(crate) fn open(ws: &mut Ws, domain: Option<String>) {
    let before = current_domain(ws);
    ws.domain_open = domain;
    if before == current_domain(ws) {
        return;
    }
    ws.drafts.cf_token = None;
    leave_zone(ws);
    if let Some(view) = before.and_then(|name| ws.domains.iter_mut().find(|view| view.name == name)) {
        check_again(view);
    }
}

/// "Advanced" of a domain is closed: its token and its records are forgotten, and its sheet goes.
pub(crate) fn leave_zone(ws: &mut Ws) {
    ws.zone_ui.forget();
    if matches!(ws.sheet, Sheet::Zone(_)) {
        ws.sheet = Sheet::None;
    }
}

/// Keeps what is typed for `owner`. Another key than the one that was checked is checked before anything is written with it, and so is the
/// saved one that is taken when the field is empty.
pub(crate) fn type_key(ws: &mut Ws, owner: &KeyFor, text: &str) {
    let pasted = pasted(owner, text);
    let is_same = match Typed::of(ws.drafts.cf_token.as_ref(), owner) {
        Typed::Here(key) => pasted.as_ref() == Some(key),
        Typed::Nothing | Typed::Elsewhere(_) => pasted.is_none(),
    };
    if !is_same {
        if let Some(view) = ws.domains.iter_mut().find(|view| view.name == owner.domain) {
            view.cf = Cf::Idle;
            view.cf_key = KeyCheck::Open;
        }
    }
    ws.drafts.cf_token = pasted;
}

/// Another company keeps the names of `domain` now: nothing the old one said is on the card, neither its lines in the way nor the button that
/// replaces them.
pub(crate) fn company_changed(ws: &mut Ws, domain: &str) {
    // the key of another domain stays in its field
    ws.drafts.cf_token = ws.drafts.cf_token.take().filter(|key| key.scope().domain != domain);
    let view = ws.domain_view(domain);
    view.cf = Cf::Idle;
    view.cf_key = KeyCheck::Open;
    if ws.zone_ui.open.as_deref() == Some(domain) {
        match company_of(ws, domain) {
            Some(Company::Other(_)) => leave_zone(ws),
            Some(Company::Cloudflare) | None => {}
        }
    }
}

/// Puts the answer of `company` on the card, unless another one keeps the names by now.
pub(crate) fn said(ws: &mut Ws, domain: &str, company: Company, cf: Cf) {
    if company_of(ws, domain) == Some(company) {
        ws.domain_view(domain).cf = cf;
    }
}

/// The key of this domain that was checked is gone: the next one is checked before anything is written.
fn check_again(view: &mut DomainView) {
    view.cf_key = KeyCheck::Open;
    match view.cf {
        Cf::Ready { .. } | Cf::ReadyAt { .. } => view.cf = Cf::Idle,
        Cf::Idle | Cf::Done(_) | Cf::Problem(_) => {}
    }
}

/// A token in the keychain was saved or removed, or that was tried. A domain may get another one now, also from a name above it: each is
/// checked again, and a check that still runs says nothing about the new one.
pub(crate) fn saved_tokens_changed(ws: &mut Ws) {
    ws.saved_tokens = SavedTokens(ws.saved_tokens.0.wrapping_add(1));
    ws.domains.iter_mut().for_each(check_again);
}

/// The line at the bottom names the company that is asked.
pub(crate) fn name_company(ws: &mut Ws, company: Company) {
    if let (Company::Other(id), Some(busy)) = (company, ws.busy.as_mut()) {
        busy.words = Words::new("azworkspace-busy-company").arg("host", id.name());
    }
}

/// Whether "Add DNS records" may write: the key it would take now was checked, and the last call worked.
pub(crate) fn may_write(view: &DomainView) -> bool {
    match (view.cf_key, &view.cf) {
        (KeyCheck::Good, Cf::Ready { .. } | Cf::ReadyAt { .. } | Cf::Done(_)) => true,
        (KeyCheck::Good, Cf::Idle | Cf::Problem(_)) | (KeyCheck::Open, _) => false,
    }
}

/// Puts the end of a check on the card, unless another key stands in the field or in the keychain by now.
pub(crate) fn check_ended(ws: &mut Ws, domain: &str, company: Company, key: &KeyFrom, cf: Cf) {
    if !token(ws, domain).is_ok_and(|(of, now)| of == company && now == *key) {
        return;
    }
    let good = match cf {
        Cf::Ready { .. } | Cf::ReadyAt { .. } => KeyCheck::Good,
        Cf::Idle | Cf::Done(_) | Cf::Problem(_) => KeyCheck::Open,
    };
    let view = ws.domain_view(domain);
    view.cf = cf;
    view.cf_key = good;
}

/// Where the key for a call comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyFrom {
    /// The field, with what the key is for.
    Typed(Arc<Scoped<KeyFor>>),
    /// The field is empty: the token that "Advanced" or "Connect" of a page saved for the zone. The job reads it.
    Saved(SavedTokens),
}

impl KeyFrom {
    /// The key for `what`; one for another domain or another company is none. Blocking: a worker calls it.
    pub(crate) fn read(&self, keyring: &dyn KeyringStore, what: &KeyFor) -> Result<Arc<Scoped<KeyFor>>, Words> {
        let none = || Words::new("azworkspace-cf-no-token");
        match (self, what.company) {
            (KeyFrom::Typed(key), _) => match Typed::of(Some(key.as_ref()), what) {
                Typed::Here(_) => Ok(key.clone()),
                Typed::Nothing | Typed::Elsewhere(_) => Err(none()),
            },
            // the tokens of the keychain are those of Cloudflare
            (KeyFrom::Saved(_), Company::Cloudflare) => match ws_zone::load(keyring, &what.domain)? {
                LoadEnd::Found(kept) => Ok(Arc::new(Scoped::new(what.clone(), SecretText::new(kept.token.expose())))),
                LoadEnd::Nothing => Err(none()),
            },
            (KeyFrom::Saved(_), Company::Other(_)) => Err(none()),
        }
    }
}

/// The company that keeps the names of `domain` and where its key comes from, or why there is none to send.
pub(crate) fn token(ws: &Ws, domain: &str) -> Result<(Company, KeyFrom), Words> {
    let Some(company) = company_of(ws, domain) else {
        return Err(Words::new("azworkspace-cf-no-company").arg("domain", domain));
    };
    let typed = match Typed::of(ws.drafts.cf_token.as_ref(), &KeyFor { domain: domain.to_string(), company }) {
        Typed::Here(key) => key.try_map(well_formed)?,
        Typed::Nothing | Typed::Elsewhere(_) => None,
    };
    match (typed, company) {
        (Some(key), _) => Ok((company, KeyFrom::Typed(Arc::new(key)))),
        (None, Company::Cloudflare) => Ok((company, KeyFrom::Saved(ws.saved_tokens))),
        (None, Company::Other(_)) => Err(Words::new("azworkspace-pageconnect-provider-key-empty")),
    }
}

/// The typed key without the white space around it, when it is one the company could have given; `None` when nothing but white space is typed.
fn well_formed(what: &KeyFor, text: &str) -> Result<Option<SecretText>, Words> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match what.company {
        Company::Other(id) => {
            SavedKey::new(id, &pasted_fields(id, text)?)?;
        }
        Company::Cloudflare if text.len() > KEY_MAX || text.chars().any(char::is_whitespace) => return Err(Words::new("azworkspace-cf-token-shape")),
        Company::Cloudflare => {}
    }
    Ok(Some(SecretText::new(text)))
}

/// The company that keeps the names of this domain, when the app can write its lines: the name
/// servers the discovery read say so, else the company saved with the domain.
pub(crate) fn native_preset(ws: &Ws, view: &DomainView) -> Option<&'static Preset> {
    let by_servers = view.discovery.as_ref().and_then(|found| match presets::dns_host(&found.name_servers) {
        DnsHost::Known(preset) => Some(preset),
        DnsHost::Unknown(_) | DnsHost::None => None,
    });
    let by_record = ws
        .workspace
        .domain(&view.name)
        .and_then(|d| d.provider.as_deref())
        .and_then(|name| presets::PRESETS.iter().find(|p| p.name == name));
    by_servers.or(by_record).filter(|p| p.api == Api::Native || ProviderId::from_slug(p.id).is_some())
}

/// Where a key works that was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Works {
    /// At Cloudflare, with what it says about the domain.
    Cloudflare(Zone),
    At(ProviderId),
}

/// The zone that was found for `domain`, when Cloudflare answers for it.
fn in_use(found: Option<Zone>, domain: &str) -> Result<Works, Words> {
    match found {
        Some(zone) if zone.status == "active" => Ok(Works::Cloudflare(zone)),
        Some(zone) => Err(Words::new("azworkspace-cf-zone-pending").arg("domain", &zone.name).arg("status", &zone.status)),
        None => Err(Words::new("azworkspace-cf-no-zone").arg("domain", domain)),
    }
}

/// The key of the other company as its fields.
fn key_of(id: ProviderId, key: &Scoped<KeyFor>) -> Result<SavedKey, Words> {
    key.with(|_, text| SavedKey::new(id, &pasted_fields(id, text)?))
}

/// Asks the company the key is for whether it works and the domain it is for is in its account, and in use there.
pub(crate) fn check(http: &dyn Transport, limits: &Limits, key: &Scoped<KeyFor>) -> Result<Works, Words> {
    let domain = key.scope().domain.as_str();
    match key.scope().company {
        Company::Cloudflare => {
            let client = Cloudflare::new(http, key.with(|_, text| Secret::new(text)), Endpoints::production(), limits.clone());
            client.verify_token()?;
            in_use(client.find_zone(domain)?, domain)
        }
        Company::Other(id) => {
            providers::connect(&key_of(id, key)?, &Site::Production, http, &SystemPace, limits.clone())?.check(domain)?;
            Ok(Works::At(id))
        }
    }
}

/// Writes the lines at the company the key is for (`replace`: also the lines of the user's that are in the way). `wanted` names the domain it
/// is for.
fn write(http: &dyn Transport, limits: &Limits, wanted: &Wanted, key: &Scoped<KeyFor>, replace: bool) -> Result<WriteReport, Words> {
    match key.scope().company {
        Company::Cloudflare => {
            let client = Cloudflare::new(http, key.with(|_, text| Secret::new(text)), Endpoints::production(), limits.clone());
            CloudflareWriter { client: &client, replace_conflicts: replace }.write(wanted)
        }
        Company::Other(id) => {
            let api = providers::connect(&key_of(id, key)?, &Site::Production, http, &SystemPace, limits.clone())?;
            ProviderWriter { api: api.as_ref(), replace_conflicts: replace }.write(wanted)
        }
    }
}

/// Writes with the key that `from` names, which has to be the one for the zone of `wanted` at `company`. The saved token is read only now, and
/// the keychain may hold another one than when the card was checked: it is checked once more first. Blocking: a worker calls it.
pub(crate) fn write_from(http: &dyn Transport, keyring: &dyn KeyringStore, limits: &Limits, wanted: &Wanted, company: Company, from: &KeyFrom, replace: bool) -> Result<WriteReport, Words> {
    let key = from.read(keyring, &KeyFor { domain: wanted.zone.clone(), company })?;
    match from {
        KeyFrom::Typed(_) => {}
        KeyFrom::Saved(_) => {
            let _works = check(http, limits, &key)?;
        }
    }
    write(http, limits, wanted, &key, replace)
}

/// What a check of the key found: the domain's zone, or why not.
pub(crate) fn checked(works: Result<Works, Words>) -> Cf {
    match works {
        Ok(Works::At(company)) => Cf::ReadyAt { company },
        Ok(Works::Cloudflare(zone)) => Cf::Ready { zone: zone.name, account: zone.account_name },
        Err(words) => Cf::Problem(words),
    }
}

/// What the writing found.
pub(crate) fn written(result: Result<WriteReport, Words>) -> Cf {
    match result {
        Ok(done) => Cf::Done(Box::new(done)),
        Err(words) => Cf::Problem(words),
    }
}

/// The names of some lines, for a sentence (the first few).
fn names_of(lines: &[String]) -> String {
    const SHOWN: usize = 4;
    let mut names: Vec<&str> = lines.iter().take(SHOWN).map(String::as_str).collect();
    let rest = lines.len().saturating_sub(SHOWN);
    let more = format!("+{rest}");
    if rest > 0 {
        names.push(&more);
    }
    names.join(", ")
}

/// One line of the answer: a dot and the words.
fn line(id: &str, level: Level, text: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(level), plain(text)]).with_id(id)
}

/// What to paste and where the company makes it, and the field for it.
fn key_part(ws: &Ws, app: &RefAny, owner: &KeyFor) -> Vec<Dom> {
    let placeholder = match owner.company {
        Company::Cloudflare => "azworkspace-cf-key-placeholder-saved",
        Company::Other(_) => "azworkspace-cf-key-placeholder",
    };
    let nothing = SecretText::default();
    let typed = match Typed::of(ws.drafts.cf_token.as_ref(), owner) {
        Typed::Here(key) => key.secret(),
        Typed::Nothing | Typed::Elsewhere(_) => &nothing,
    };
    let field = |label: &str| secret_field(app, Field::CfToken(owner.clone()), typed, label, placeholder, "workspace-cf-token", "gap: 3px; max-width: 420px;");
    let Company::Other(id) = owner.company else {
        return vec![muted(&t("azworkspace-cf-where")), field("azworkspace-cf-key")];
    };
    let mut out = vec![plain(&ws_look::say(&id.help()))];
    if id.key_fields().len() > 1 {
        let names: Vec<String> = id.key_fields().iter().map(|part| t(part.label)).collect();
        out.push(muted(&t_args("azworkspace-cf-parts", &[("names", Arg::from(names.join(", ")))])).with_id("workspace-cf-parts"));
    }
    out.push(field("azworkspace-pageconnect-provider-key-field"));
    out
}

/// The card of the names page for a domain whose company takes a key.
///
/// `list` is what else can be done with the domain: it is behind the same "...".
pub(crate) fn card(ws: &Ws, app: &RefAny, view: &DomainView, preset: &Preset, lines: usize, list: Commands<Act>) -> Vec<Dom> {
    let domain = view.name.clone();
    let company = Company::of(preset);
    let owner = KeyFor { domain: domain.clone(), company };
    let mut out = vec![heading(&t_args("azworkspace-cf-title", &[("host", Arg::from(preset.name))]))];
    out.extend(key_part(ws, app, &owner));
    let running = ws.running > 0;
    let ready = may_write(view);
    // the next step is the button: the key is tried first, then the lines are written
    let check = again("workspace-cf-check", "azworkspace-cf-check", Act::CfCheck(domain.clone())).held_while(running, BUSY);
    let write = Command::new("workspace-cf-write", "azworkspace-cf-write", "add", Act::CfWrite { domain: domain.clone(), replace: false })
        .held_while(!ready, "azworkspace-cf-need-check")
        .held_while(running, BUSY);
    let list = if ready { list.main(write).with(check) } else { list.main(check).with(write) };
    let is_kept = matches!(Typed::of(ws.drafts.cf_token.as_ref(), &owner), Typed::Here(_));
    // only the field is emptied
    let list = list.with_some(is_kept.then(|| Command::new("workspace-cf-forget", "azworkspace-cf-forget", "backspace", Act::CfForget(domain.clone()))));
    out.push(page_bar(app, &list));
    match &view.cf {
        Cf::Idle => {}
        Cf::ReadyAt { company } => out.push(line(
            "workspace-cf-ready",
            Level::Ok,
            &t_args("azworkspace-cf-ready-plain", &[("domain", Arg::from(domain.as_str())), ("host", Arg::from(company.name())), ("count", Arg::from(lines))]),
        )),
        Cf::Ready { zone, account } => out.push(line(
            "workspace-cf-ready",
            Level::Ok,
            &t_args("azworkspace-cf-ready", &[("domain", Arg::from(zone.as_str())), ("account", Arg::from(account.as_str())), ("count", Arg::from(lines))]),
        )),
        Cf::Done(report) => {
            let done = &report.written;
            out.push(line(
                "workspace-cf-done",
                Level::Ok,
                &t_args("azworkspace-cf-done", &[("created", Arg::from(done.created.len())), ("kept", Arg::from(done.kept.len()))]),
            ));
            if !done.replaced.is_empty() {
                out.push(line(
                    "workspace-cf-replaced",
                    Level::Warn,
                    &t_args("azworkspace-cf-replaced", &[("count", Arg::from(done.replaced.len())), ("names", Arg::from(names_of(&done.replaced)))]),
                ));
            }
            if !done.conflicts.is_empty() {
                out.push(line(
                    "workspace-cf-conflicts",
                    Level::Warn,
                    &t_args("azworkspace-cf-conflicts", &[("count", Arg::from(done.conflicts.len())), ("names", Arg::from(names_of(&done.conflicts)))]),
                ));
                out.push(muted(&t("azworkspace-cf-replace-note")));
                out.push(controls(vec![button(app, "azworkspace-cf-replace", "workspace-cf-replace", Act::CfWrite { domain: domain.clone(), replace: true })]));
            }
            for note in &report.notes {
                out.push(line("workspace-cf-note", Level::Warn, &ws_look::say(note)));
            }
        }
        Cf::Problem(words) => out.push(line("workspace-cf-problem", Level::Warn, &ws_look::say(words))),
    }
    // what to watch for when a line is typed by hand is no help here, only what Cloudflare does with a line it holds
    if let Some(key) = preset.trap_key.filter(|_| company == Company::Cloudflare) {
        out.push(muted(&t(key)));
    }
    out
}

#[cfg(test)]
#[path = "ws_cloudflare_test.rs"]
mod ws_cloudflare_test;
