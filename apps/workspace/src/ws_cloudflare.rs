//! The lines of a domain whose names are kept at Cloudflare or at one of the companies of
//! `providers`: the app writes them with a key the user pastes. The key is checked first (the key
//! works, the domain is in the account), then the lines are added. A line of the user's own that is
//! in the way is left alone unless the user says to replace it.
//!
//! A pasted key is in the field and in the one job that uses it, until the person presses "Save": then it is in the keychain, under the
//! entry that the website page (`ws_connect`) and "Advanced" (`ws_zone`) read too, so one key is pasted once for the mail and the website
//! of a domain. With an empty field the job takes the saved one. A key is not in `workspace.json`, not in a log, not on a command line.
//! The client, the plan and the writing are the core crate's (`cloudflare`, `providers`, `dns_writer`). This file
//! holds what the page knows and draws it.

use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    cloudflare::{Cloudflare, Endpoints, InTheWay, Zone},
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
    ws_move_dns::KeyDraft,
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

/// The key in the field of the card. It prints as `***`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum PastedKey {
    #[default]
    None,
    For(KeyFor, KeyDraft),
}

impl PastedKey {
    /// Keeps `text`, as it stands in the field drawn for `owner`.
    pub(crate) fn typed(owner: &KeyFor, text: &str) -> PastedKey {
        if text.is_empty() {
            PastedKey::None
        } else {
            PastedKey::For(owner.clone(), KeyDraft(text.to_string()))
        }
    }

    /// The text for `owner`; empty when the key was pasted for another domain or another company.
    fn text_for(&self, owner: &KeyFor) -> &str {
        match self {
            PastedKey::For(of, text) if of == owner => &text.0,
            PastedKey::For(..) | PastedKey::None => "",
        }
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        match self {
            PastedKey::For(_, text) => &text.0,
            PastedKey::None => "",
        }
    }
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
    ws.drafts.cf_token = PastedKey::None;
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
    if ws.drafts.cf_token.text_for(owner) != text {
        if let Some(view) = ws.domains.iter_mut().find(|view| view.name == owner.domain) {
            view.cf = Cf::Idle;
            view.cf_key = KeyCheck::Open;
        }
    }
    ws.drafts.cf_token = PastedKey::typed(owner, text);
}

/// Another company keeps the names of `domain` now: nothing the old one said is on the card, neither its lines in the way nor the button that
/// replaces them.
pub(crate) fn company_changed(ws: &mut Ws, domain: &str) {
    match &ws.drafts.cf_token {
        PastedKey::For(owner, _) if owner.domain == domain => ws.drafts.cf_token = PastedKey::None,
        // the key of another domain stays in its field
        PastedKey::For(..) | PastedKey::None => {}
    }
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
    /// The field.
    Typed(Secret),
    /// The field is empty: the key in the keychain, saved here, by "Advanced" or by the page of a website. The job reads it.
    Saved(SavedTokens),
}

/// A key in the form that its company takes.
#[derive(Clone)]
pub(crate) enum CompanyKey {
    Cloudflare(Secret),
    Other(ProviderId, SavedKey),
}

impl CompanyKey {
    /// The key in the text that was pasted for `company`.
    fn of(company: Company, text: &str) -> Result<CompanyKey, Words> {
        match company {
            Company::Cloudflare => Ok(CompanyKey::Cloudflare(Secret::new(text))),
            Company::Other(id) => Ok(CompanyKey::Other(id, SavedKey::new(id, &pasted_fields(id, text)?)?)),
        }
    }
}

impl KeyFrom {
    /// The key itself. Blocking: a worker calls it.
    pub(crate) fn read(self, keyring: &dyn KeyringStore, domain: &str, company: Company) -> Result<CompanyKey, Words> {
        match (self, company) {
            (KeyFrom::Typed(key), _) => CompanyKey::of(company, key.expose()),
            (KeyFrom::Saved(_), Company::Cloudflare) => match ws_zone::load(keyring, domain)? {
                LoadEnd::Found(kept) => Ok(CompanyKey::Cloudflare(kept.token)),
                LoadEnd::Nothing => Err(Words::new("azworkspace-cf-no-token")),
            },
            (KeyFrom::Saved(_), Company::Other(id)) => match SavedKey::load(id, keyring)? {
                Some(key) => Ok(CompanyKey::Other(id, key)),
                None => Err(Words::new("azworkspace-pageconnect-no-provider-key").arg("provider", id.name())),
            },
        }
    }
}

/// The company that keeps the names of `domain` and where its key comes from, or why there is none to send.
pub(crate) fn token(ws: &Ws, domain: &str) -> Result<(Company, KeyFrom), Words> {
    let Some(company) = company_of(ws, domain) else {
        return Err(Words::new("azworkspace-cf-no-company").arg("domain", domain));
    };
    let text = ws.drafts.cf_token.text_for(&KeyFor { domain: domain.to_string(), company }).trim();
    if text.is_empty() {
        return Ok((company, KeyFrom::Saved(ws.saved_tokens)));
    }
    match company {
        Company::Other(_) => {
            let _in_its_form = CompanyKey::of(company, text)?;
        }
        Company::Cloudflare => {
            if text.len() > KEY_MAX || text.chars().any(char::is_whitespace) {
                return Err(Words::new("azworkspace-cf-token-shape"));
            }
        }
    }
    Ok((company, KeyFrom::Typed(Secret::new(text))))
}

/// The company of this name, when the app knows it.
pub(crate) fn known(name: &str) -> Option<&'static Preset> {
    presets::PRESETS.iter().find(|p| p.name == name)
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
        .and_then(known);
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

/// Asks the company whether the key works and the domain is in its account, and in use there.
pub(crate) fn check(http: &dyn Transport, limits: &Limits, domain: &str, key: &CompanyKey) -> Result<Works, Words> {
    match key {
        CompanyKey::Cloudflare(token) => {
            let client = Cloudflare::new(http, token.clone(), Endpoints::production(), limits.clone());
            client.verify_token()?;
            in_use(client.find_zone(domain)?, domain)
        }
        CompanyKey::Other(id, key) => {
            let pace = SystemPace;
            providers::connect(*id, key, &Site::Production, http, &pace, limits.clone())?.check(domain)?;
            Ok(Works::At(*id))
        }
    }
}

/// Writes the lines at the company.
fn write(http: &dyn Transport, limits: &Limits, wanted: &Wanted, key: CompanyKey, in_the_way: InTheWay) -> Result<WriteReport, Words> {
    match key {
        CompanyKey::Cloudflare(token) => {
            let client = Cloudflare::new(http, token, Endpoints::production(), limits.clone());
            CloudflareWriter { client: &client, in_the_way }.write(wanted)
        }
        CompanyKey::Other(id, key) => {
            let pace = SystemPace;
            let api = providers::connect(id, &key, &Site::Production, http, &pace, limits.clone())?;
            ProviderWriter { api: api.as_ref(), in_the_way }.write(wanted)
        }
    }
}

/// Writes with the key that `from` names. The saved token is read only now, and the keychain may hold another one than when the card was
/// checked: it is checked once more first. Blocking: a worker calls it.
pub(crate) fn write_from(http: &dyn Transport, keyring: &dyn KeyringStore, limits: &Limits, wanted: &Wanted, company: Company, from: KeyFrom, in_the_way: InTheWay) -> Result<WriteReport, Words> {
    let is_saved = matches!(from, KeyFrom::Saved(_));
    let key = from.read(keyring, &wanted.zone, company)?;
    if is_saved {
        let _works = check(http, limits, &wanted.zone, &key)?;
    }
    write(http, limits, wanted, key, in_the_way)
}

/// "Save": puts the typed key into the keychain, where the website page and "Advanced" find it. It is checked once more first: only a key
/// that works for `domain` takes the place of the saved one. A token of Cloudflare is saved for its zone, a key of another company for that
/// company. Blocking: a worker calls it.
pub(crate) fn keep(http: &dyn Transport, keyring: &dyn KeyringStore, limits: &Limits, domain: &str, company: Company, typed: &Secret) -> Result<(), Words> {
    let key = CompanyKey::of(company, typed.expose())?;
    match (check(http, limits, domain, &key)?, key) {
        (Works::Cloudflare(zone), CompanyKey::Cloudflare(token)) => ws_zone::replace(keyring, domain, zone.name, token),
        (Works::At(_), CompanyKey::Other(_, key)) => key.save(keyring),
        (Works::Cloudflare(_), CompanyKey::Other(..)) | (Works::At(_), CompanyKey::Cloudflare(_)) => Err(Words::new("azworkspace-cf-need-check")),
    }
}

/// Puts the end of "Save" into the window. The field is empty after it, and the card goes on with the saved key, which is the one that was
/// checked. A key that was typed meanwhile stays in the field and is checked by itself.
pub(crate) fn kept(ws: &mut Ws, domain: &str, company: Company, typed: &Secret, result: Result<(), Words>) {
    let before = ws.domain_view_of(domain).map(|view| view.cf.clone()).unwrap_or_default();
    let is_same = token(ws, domain).is_ok_and(|(of, now)| of == company && now == KeyFrom::Typed(typed.clone()));
    // a refusal counts: how far the keychain came is not known
    saved_tokens_changed(ws);
    if let Err(words) = result {
        ws.notice = Some(words);
        return;
    }
    if ws.zone_ui.open.as_deref() == Some(domain) {
        // it shows the token from before; opened again, it reads the new one
        leave_zone(ws);
    }
    if is_same {
        ws.drafts.cf_token = PastedKey::None;
        let view = ws.domain_view(domain);
        view.cf = before;
        view.cf_key = KeyCheck::Good;
    }
    ws.notice = Some(Words::new("azworkspace-cf-key-saved"));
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
        Company::Other(_) => "azworkspace-cf-key-placeholder-saved-key",
    };
    let field = |label: &str| secret_field(app, Field::CfToken(owner.clone()), ws.drafts.cf_token.text_for(owner), label, placeholder, "workspace-cf-token", "gap: 3px; max-width: 420px;");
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
    let write = Command::new("workspace-cf-write", "azworkspace-cf-write", "add", Act::CfWrite { domain: domain.clone(), in_the_way: InTheWay::Leave })
        .held_while(!ready, "azworkspace-cf-need-check")
        .held_while(running, BUSY);
    let list = if ready { list.main(write).with(check) } else { list.main(check).with(write) };
    let is_kept = !ws.drafts.cf_token.text_for(&owner).is_empty();
    // only the field is emptied
    let list = list.with_some((is_kept && ready).then(|| Command::new("workspace-cf-keep", "azworkspace-pageconnect-save-key", "save", Act::CfKeep(domain.clone())).held_while(running, BUSY)));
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
                out.push(controls(vec![button(app, "azworkspace-cf-replace", "workspace-cf-replace", Act::CfWrite { domain: domain.clone(), in_the_way: InTheWay::Replace })]));
            }
            if !done.held.is_empty() {
                out.push(line("workspace-cf-held", Level::Ok, &t_args("azworkspace-cf-held", &[("names", Arg::from(names_of(&done.held)))])));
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
