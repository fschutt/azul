//! One DNS record of a zone at Cloudflare, by the hand of a person: the list, add one, change one, delete one.
//!
//! - Exactly the record that was picked is changed or deleted. Before it is, it is read again: when it is not what the person was
//!   shown any more, nothing is written and the new state comes back.
//! - A record that a person adds carries no comment of Azlin, so no other part of the app takes it for one of its own.
//! - A change sends the name and the value of the person and the TTL and the proxy switch the record has. Everything else of the
//!   record is not sent.
//! - A second address at a name sends every other visitor there: it is written only when the person has seen the first one.
//! - When no clear answer comes to a call that writes, the end is `Unsure`: the list has to be read again.

use std::net::{Ipv4Addr, Ipv6Addr};

use azul_storage::transport::Method;
use serde_json::{json, Value};

use crate::{
    cloudflare::{record_of, safe_id, txt_text, CfRecord, Cloudflare, Fault, TxtForm},
    words::{Outcome, Words},
};

/// The longest text of a TXT record.
pub const MAX_TXT_BYTES: usize = 2048;
/// The longest string inside a TXT record.
const TXT_STRING_BYTES: usize = 255;
/// The number of an MX record whose number field is empty.
const USUAL_PRIORITY: u16 = 10;

/// The kinds a person can add and change here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RecordKind {
    #[default]
    A,
    Aaaa,
    Cname,
    Txt,
    Mx,
}

impl RecordKind {
    pub const ALL: [RecordKind; 5] = [RecordKind::A, RecordKind::Aaaa, RecordKind::Cname, RecordKind::Txt, RecordKind::Mx];

    /// The name of the kind in DNS.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            RecordKind::A => "A",
            RecordKind::Aaaa => "AAAA",
            RecordKind::Cname => "CNAME",
            RecordKind::Txt => "TXT",
            RecordKind::Mx => "MX",
        }
    }

    /// The kind of a record of the list, `None` for one of the other kinds (NS, SRV, CAA, ...).
    #[must_use]
    pub fn of(label: &str) -> Option<RecordKind> {
        RecordKind::ALL.into_iter().find(|kind| kind.label() == label)
    }

    /// Whether the value is the address of a server.
    fn is_address(self) -> bool {
        match self {
            RecordKind::A | RecordKind::Aaaa => true,
            RecordKind::Cname | RecordKind::Txt | RecordKind::Mx => false,
        }
    }

    /// Whether an answer of this kind is an address, which Cloudflare can hide behind its proxy.
    fn proxiable(self) -> bool {
        match self {
            RecordKind::A | RecordKind::Aaaa | RecordKind::Cname => true,
            RecordKind::Txt | RecordKind::Mx => false,
        }
    }
}

/// Who looks after a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeper {
    Person,
    /// A service of Cloudflare made it and only that service changes it.
    Cloudflare,
}

/// A record of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneRecord {
    pub record: CfRecord,
    pub keeper: Keeper,
}

impl ZoneRecord {
    fn of(value: &Value) -> Option<ZoneRecord> {
        let read_only = value.get("meta").and_then(|m| m.get("read_only")).and_then(Value::as_bool).unwrap_or(false);
        Some(ZoneRecord { record: record_of(value)?, keeper: if read_only { Keeper::Cloudflare } else { Keeper::Person } })
    }

    /// The value as a person writes it: a text without the quotes around it.
    #[must_use]
    pub fn value(&self) -> String {
        match RecordKind::of(&self.record.kind) {
            Some(RecordKind::Txt) => txt_text(&self.record.content),
            Some(RecordKind::A | RecordKind::Aaaa | RecordKind::Cname | RecordKind::Mx) | None => self.record.content.trim().to_string(),
        }
    }

    /// The number of an MX record.
    #[must_use]
    pub fn priority(&self) -> Option<u16> {
        self.record.priority
    }
}

/// What the fields of the sheet hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordDraft {
    pub kind: RecordKind,
    /// `wp`, `wp.example.org`, or `@` for the domain itself.
    pub name: String,
    pub value: String,
    /// Only for MX; empty means 10.
    pub priority: String,
}

/// What is wrong with the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftFault {
    NameEmpty,
    NameInvalid,
    /// The name ends with a dot and is not in the zone.
    NameOutside,
    ValueEmpty,
    NotIpv4,
    NotIpv6,
    NotHost,
    PointsToItself,
    TextTooLong,
    TextUnreadable,
    PriorityInvalid,
}

impl DraftFault {
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            DraftFault::NameEmpty => "azworkspace-zone-fault-name-empty",
            DraftFault::NameInvalid => "azworkspace-zone-fault-name",
            DraftFault::NameOutside => "azworkspace-zone-fault-outside",
            DraftFault::ValueEmpty => "azworkspace-zone-fault-value-empty",
            DraftFault::NotIpv4 => "azworkspace-zone-fault-ipv4",
            DraftFault::NotIpv6 => "azworkspace-zone-fault-ipv6",
            DraftFault::NotHost => "azworkspace-zone-fault-host",
            DraftFault::PointsToItself => "azworkspace-zone-fault-itself",
            DraftFault::TextTooLong => "azworkspace-zone-fault-long",
            DraftFault::TextUnreadable => "azworkspace-zone-fault-text",
            DraftFault::PriorityInvalid => "azworkspace-zone-fault-priority",
        })
    }
}

/// A record that can be written: every field is checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRecord {
    pub kind: RecordKind,
    /// The whole name, lower case, without the final dot.
    pub name: String,
    /// The value as a person reads it; a text without quotes.
    pub value: String,
    /// `Some` for MX only.
    pub priority: Option<u16>,
}

/// The labels of a name in DNS: letters, digits, `-` and `_`, 1 to 63 characters each.
fn labels_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 253 && name.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !l.starts_with('-') && !l.ends_with('-'))
}

/// `name` is the zone or a name in it.
fn inside(name: &str, zone: &str) -> bool {
    name == zone || name.strip_suffix(zone).is_some_and(|front| front.ends_with('.'))
}

/// Whether [`full_name`] puts the zone behind what was typed: not behind `@`, and not behind a whole name.
#[must_use]
pub fn zone_is_added(typed: &str, zone: &str) -> bool {
    let typed = typed.trim().to_ascii_lowercase();
    typed != "@" && !typed.ends_with('.') && !inside(&typed, zone)
}

/// The whole name of what was typed: `wp` in the zone `example.org` is `wp.example.org`, `@` is the zone.
///
/// # Errors
///
/// [`DraftFault::NameEmpty`], [`DraftFault::NameInvalid`], [`DraftFault::NameOutside`].
pub fn full_name(typed: &str, zone: &str) -> Result<String, DraftFault> {
    let typed = typed.trim().to_ascii_lowercase();
    if typed.is_empty() {
        return Err(DraftFault::NameEmpty);
    }
    let name = match typed.strip_suffix('.') {
        _ if typed == "@" => zone.to_string(),
        Some(whole) if inside(whole, zone) => whole.to_string(),
        Some(_) => return Err(DraftFault::NameOutside),
        None if inside(&typed, zone) => typed,
        None => format!("{typed}.{zone}"),
    };
    let checked = name.strip_prefix("*.").unwrap_or(&name);
    if labels_ok(checked) && name.len() <= 253 {
        Ok(name)
    } else {
        Err(DraftFault::NameInvalid)
    }
}

/// A host name as the value of a CNAME or MX record.
fn host_value(typed: &str) -> Result<String, DraftFault> {
    let host = typed.trim_end_matches('.').to_ascii_lowercase();
    let address = host.parse::<std::net::IpAddr>().is_ok();
    if host.contains('.') && !address && labels_ok(&host) {
        Ok(host)
    } else {
        Err(DraftFault::NotHost)
    }
}

/// The text that somebody typed, or pasted as it stands in a zone file.
fn text_typed(typed: &str) -> Result<String, DraftFault> {
    match TxtForm::of(typed) {
        TxtForm::Plain => Ok(typed.trim().to_string()),
        TxtForm::Strings(text) => Ok(text),
        TxtForm::Unreadable => Err(DraftFault::TextUnreadable),
    }
}

impl RecordDraft {
    /// The fields as a new record of `zone`.
    ///
    /// # Errors
    ///
    /// The first field that is wrong.
    pub fn read(&self, zone: &str) -> Result<NewRecord, DraftFault> {
        self.read_with(zone, text_typed)
    }

    /// The fields as what the record `shown` is changed to. A text that was not touched stays as it is, with the space and the
    /// quotes that belong to it.
    ///
    /// # Errors
    ///
    /// The first field that is wrong.
    pub fn read_change(&self, zone: &str, shown: &ZoneRecord) -> Result<NewRecord, DraftFault> {
        let before = shown.value();
        // quotes that the text has are its own, but not the ones of a value that cannot be read and is shown as it stands
        let own_quotes = before.starts_with('"') && TxtForm::of(&shown.record.content) != TxtForm::Unreadable;
        self.read_with(zone, |typed| {
            if typed == before {
                Ok(before.clone())
            } else if own_quotes {
                Ok(typed.trim().to_string())
            } else {
                text_typed(typed)
            }
        })
    }

    /// `text_of`: the value of a TXT record that the field stands for.
    fn read_with(&self, zone: &str, text_of: impl Fn(&str) -> Result<String, DraftFault>) -> Result<NewRecord, DraftFault> {
        let name = full_name(&self.name, zone)?;
        let typed = self.value.trim();
        if typed.is_empty() {
            return Err(DraftFault::ValueEmpty);
        }
        let value = match self.kind {
            RecordKind::A => typed.parse::<Ipv4Addr>().map_err(|_| DraftFault::NotIpv4)?.to_string(),
            RecordKind::Aaaa => typed.parse::<Ipv6Addr>().map_err(|_| DraftFault::NotIpv6)?.to_string(),
            RecordKind::Cname | RecordKind::Mx => host_value(typed)?,
            RecordKind::Txt => {
                let text = text_of(&self.value)?;
                if text.is_empty() {
                    return Err(DraftFault::ValueEmpty);
                }
                if text.chars().any(char::is_control) {
                    return Err(DraftFault::TextUnreadable);
                }
                if text.len() > MAX_TXT_BYTES {
                    return Err(DraftFault::TextTooLong);
                }
                text
            }
        };
        if self.kind == RecordKind::Cname && value == name {
            return Err(DraftFault::PointsToItself);
        }
        let priority = match self.kind {
            RecordKind::Mx if self.priority.trim().is_empty() => Some(USUAL_PRIORITY),
            RecordKind::Mx => Some(self.priority.trim().parse::<u16>().map_err(|_| DraftFault::PriorityInvalid)?),
            RecordKind::A | RecordKind::Aaaa | RecordKind::Cname | RecordKind::Txt => None,
        };
        Ok(NewRecord { kind: self.kind, name, value, priority })
    }

    /// The fields for a record that is changed. `None` for a kind that is not changed here.
    #[must_use]
    pub fn of(shown: &ZoneRecord) -> Option<RecordDraft> {
        let kind = RecordKind::of(&shown.record.kind)?;
        Some(RecordDraft { kind, name: shown.record.name.clone(), value: shown.value(), priority: shown.record.priority.map(|p| p.to_string()).unwrap_or_default() })
    }
}

impl NewRecord {
    /// Whether `there` is this record.
    #[must_use]
    pub fn is(&self, there: &ZoneRecord) -> bool {
        if RecordKind::of(&there.record.kind) != Some(self.kind) || there.record.name != self.name {
            return false;
        }
        let value = there.value();
        match self.kind {
            RecordKind::A => value.parse::<Ipv4Addr>().is_ok_and(|a| a.to_string() == self.value),
            RecordKind::Aaaa => value.parse::<Ipv6Addr>().is_ok_and(|a| a.to_string() == self.value),
            RecordKind::Cname => value.trim_end_matches('.').eq_ignore_ascii_case(&self.value),
            RecordKind::Mx => value.trim_end_matches('.').eq_ignore_ascii_case(&self.value) && there.record.priority == self.priority,
            RecordKind::Txt => value == self.value,
        }
    }

    /// The value as Cloudflare takes it: a text goes in quotes, cut into strings of 255 bytes.
    fn content(&self) -> String {
        match self.kind {
            RecordKind::A | RecordKind::Aaaa | RecordKind::Cname | RecordKind::Mx => self.value.clone(),
            RecordKind::Txt => {
                let mut strings = vec![String::new()];
                let mut bytes = 0;
                for ch in self.value.chars() {
                    if bytes + ch.len_utf8() > TXT_STRING_BYTES {
                        strings.push(String::new());
                        bytes = 0;
                    }
                    bytes += ch.len_utf8();
                    if let Some(last) = strings.last_mut() {
                        if matches!(ch, '"' | '\\') {
                            last.push('\\');
                        }
                        last.push(ch);
                    }
                }
                strings.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(" ")
            }
        }
    }

    fn body(&self, ttl: u32, proxied: bool) -> Value {
        let mut body = json!({ "type": self.kind.label(), "name": self.name, "content": self.content(), "ttl": ttl });
        if self.kind.proxiable() {
            body["proxied"] = json!(proxied);
        }
        if let Some(priority) = self.priority {
            body["priority"] = json!(priority);
        }
        body
    }

    /// The records of `list` that cannot stand beside this one: an alias (CNAME) shares its name with no address and no other alias.
    fn blocked_by<'l>(&self, list: impl Iterator<Item = &'l ZoneRecord>) -> Vec<ZoneRecord> {
        list.filter(|there| there.record.name == self.name)
            .filter(|there| match (self.kind, RecordKind::of(&there.record.kind)) {
                (RecordKind::Cname, Some(RecordKind::A | RecordKind::Aaaa | RecordKind::Cname)) | (RecordKind::A | RecordKind::Aaaa, Some(RecordKind::Cname)) => true,
                (RecordKind::Cname, Some(RecordKind::Txt | RecordKind::Mx) | None)
                | (RecordKind::A | RecordKind::Aaaa, Some(RecordKind::A | RecordKind::Aaaa | RecordKind::Txt | RecordKind::Mx) | None)
                | (RecordKind::Txt | RecordKind::Mx, _) => false,
            })
            .cloned()
            .collect()
    }

    /// The other addresses of the same kind at this name, when one of them is not in `agreed`.
    fn beside<'l>(&self, list: impl Iterator<Item = &'l ZoneRecord>, agreed: &[ZoneRecord]) -> Vec<ZoneRecord> {
        if !self.kind.is_address() {
            return Vec::new();
        }
        let there: Vec<ZoneRecord> = list.filter(|r| r.record.name == self.name && RecordKind::of(&r.record.kind) == Some(self.kind)).cloned().collect();
        if there.iter().all(|r| agreed.contains(r)) { Vec::new() } else { there }
    }
}

/// How "Add" ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum AddEnd {
    Added(ZoneRecord),
    /// The same record was there: nothing was sent.
    AlreadyThere(ZoneRecord),
    /// These records do not allow it at this name: nothing was sent.
    Blocked(Vec<ZoneRecord>),
    /// These addresses stand at this name already, and the person has not agreed to a second one beside them: nothing was sent.
    Beside(Vec<ZoneRecord>),
    /// The token may not add records: nothing was added.
    MayNot,
    /// No clear answer came: it may have been added.
    Unsure,
}

/// How "Edit" ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum ChangeEnd {
    Changed(ZoneRecord),
    /// The fields say what the record says: nothing was sent.
    Same,
    /// The record is not there any more: nothing was sent.
    Gone,
    /// The record is not what was shown any more: nothing was sent.
    ChangedElsewhere(ZoneRecord),
    /// These records do not allow it at this name: nothing was sent.
    Blocked(Vec<ZoneRecord>),
    /// These addresses stand at the new name already, and the person has not agreed to a second one beside them: nothing was sent.
    Beside(Vec<ZoneRecord>),
    /// The record belongs to a service of Cloudflare: nothing was sent.
    OfCloudflare,
    /// The token may not change records: nothing was changed.
    MayNot,
    /// No clear answer came: it may have been changed.
    Unsure,
}

/// How "Delete" ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum DeleteEnd {
    Deleted,
    Gone,
    ChangedElsewhere(ZoneRecord),
    OfCloudflare,
    /// The token may not delete records: it is still there.
    MayNot,
    /// No clear answer came: it may be deleted.
    Unsure,
}

/// The records of the zone, by name and kind, the domain itself first.
///
/// # Errors
///
/// The token cannot read them, there are too many, or Cloudflare cannot be reached.
pub fn list(cf: &Cloudflare<'_>, zone_id: &str) -> Outcome<Vec<ZoneRecord>> {
    let mut records: Vec<ZoneRecord> = cf.record_values(zone_id)?.iter().filter_map(ZoneRecord::of).collect();
    records.sort_by(|a, b| {
        let key = |r: &ZoneRecord| (r.record.name.split('.').count(), r.record.name.clone(), r.record.kind.clone(), r.record.priority, r.record.content.clone(), r.record.id.clone());
        key(a).cmp(&key(b))
    });
    Ok(records)
}

/// Adds one record, with the automatic TTL and without the proxy. `agreed`: the addresses at its name that the person has seen and
/// wants to keep beside it.
///
/// # Errors
///
/// Cloudflare refuses it in its own words, or cannot be reached before anything was sent.
pub fn add(cf: &Cloudflare<'_>, zone_id: &str, wanted: &NewRecord, agreed: &[ZoneRecord]) -> Outcome<AddEnd> {
    let there = list(cf, zone_id)?;
    if let Some(same) = there.iter().find(|r| wanted.is(r)) {
        return Ok(AddEnd::AlreadyThere(same.clone()));
    }
    let blocked = wanted.blocked_by(there.iter());
    if !blocked.is_empty() {
        return Ok(AddEnd::Blocked(blocked));
    }
    let beside = wanted.beside(there.iter(), agreed);
    if !beside.is_empty() {
        return Ok(AddEnd::Beside(beside));
    }
    match cf.ask(Method::Post, &format!("/zones/{}/dns_records", safe_id(zone_id)?), &[], Some(&wanted.body(1, false))) {
        Ok(value) => Ok(value.get("result").and_then(ZoneRecord::of).map_or(AddEnd::Unsure, AddEnd::Added)),
        Err(Fault::Denied { .. }) => Ok(AddEnd::MayNot),
        Err(why) if why.may_have_written() => Ok(AddEnd::Unsure),
        Err(why) => Err(why.words()),
    }
}

/// A record as it is now.
enum Now {
    Same,
    Gone,
    Other(ZoneRecord),
    OfCloudflare,
}

/// Reads the record `shown` again.
fn look_again(cf: &Cloudflare<'_>, zone_id: &str, shown: &ZoneRecord) -> Outcome<Now> {
    let value = match cf.ask(Method::Get, &record_path(zone_id, shown)?, &[], None) {
        Ok(value) => value,
        Err(why) if is_gone(&why) => return Ok(Now::Gone),
        Err(why) => return Err(why.words()),
    };
    let now = value.get("result").and_then(ZoneRecord::of).ok_or_else(|| Fault::Unreadable { status: 200 }.words())?;
    Ok(match now.keeper {
        Keeper::Cloudflare => Now::OfCloudflare,
        Keeper::Person if now == *shown => Now::Same,
        Keeper::Person => Now::Other(now),
    })
}

fn record_path(zone_id: &str, shown: &ZoneRecord) -> Outcome<String> {
    Ok(format!("/zones/{}/dns_records/{}", safe_id(zone_id)?, safe_id(&shown.record.id)?))
}

/// Cloudflare does not know the record: status 404, or the code for it.
fn is_gone(why: &Fault) -> bool {
    match why {
        Fault::Refused { status, code, .. } => *status == 404 || *code == 81044,
        Fault::NotSent | Fault::NoAnswer | Fault::RateLimited { .. } | Fault::Unreadable { .. } | Fault::Denied { .. } => false,
    }
}

/// Changes the record `shown` to `wanted`. Its TTL and its proxy switch stay. `agreed`: as in [`add`], for a record that gets another name.
///
/// # Errors
///
/// As [`add`].
pub fn change(cf: &Cloudflare<'_>, zone_id: &str, shown: &ZoneRecord, wanted: &NewRecord, agreed: &[ZoneRecord]) -> Outcome<ChangeEnd> {
    if wanted.is(shown) {
        return Ok(ChangeEnd::Same);
    }
    if wanted.name != shown.record.name {
        let there = list(cf, zone_id)?;
        let others = || there.iter().filter(|r| r.record.id != shown.record.id);
        let blocked = wanted.blocked_by(others());
        if !blocked.is_empty() {
            return Ok(ChangeEnd::Blocked(blocked));
        }
        let beside = wanted.beside(others(), agreed);
        if !beside.is_empty() {
            return Ok(ChangeEnd::Beside(beside));
        }
    }
    match look_again(cf, zone_id, shown)? {
        Now::Same => {}
        Now::Gone => return Ok(ChangeEnd::Gone),
        Now::Other(now) => return Ok(ChangeEnd::ChangedElsewhere(now)),
        Now::OfCloudflare => return Ok(ChangeEnd::OfCloudflare),
    }
    let mut body = wanted.body(shown.record.ttl, shown.record.proxied);
    // a text that was not touched goes back in the letters it came in
    if wanted.kind == RecordKind::Txt && wanted.value == shown.value() {
        body["content"] = json!(shown.record.content);
    }
    match cf.ask(Method::Patch, &record_path(zone_id, shown)?, &[], Some(&body)) {
        Ok(value) => Ok(value.get("result").and_then(ZoneRecord::of).map_or(ChangeEnd::Unsure, ChangeEnd::Changed)),
        Err(why) if is_gone(&why) => Ok(ChangeEnd::Gone),
        Err(Fault::Denied { .. }) => Ok(ChangeEnd::MayNot),
        Err(why) if why.may_have_written() => Ok(ChangeEnd::Unsure),
        Err(why) => Err(why.words()),
    }
}

/// Deletes the record `shown`.
///
/// # Errors
///
/// As [`add`].
pub fn delete(cf: &Cloudflare<'_>, zone_id: &str, shown: &ZoneRecord) -> Outcome<DeleteEnd> {
    match look_again(cf, zone_id, shown)? {
        Now::Same => {}
        Now::Gone => return Ok(DeleteEnd::Gone),
        Now::Other(now) => return Ok(DeleteEnd::ChangedElsewhere(now)),
        Now::OfCloudflare => return Ok(DeleteEnd::OfCloudflare),
    }
    match cf.ask_delete(&record_path(zone_id, shown)?, &shown.record.id) {
        Ok(()) => Ok(DeleteEnd::Deleted),
        Err(why) if is_gone(&why) => Ok(DeleteEnd::Gone),
        Err(Fault::Denied { .. }) => Ok(DeleteEnd::MayNot),
        Err(why) if why.may_have_written() => Ok(DeleteEnd::Unsure),
        Err(why) => Err(why.words()),
    }
}

#[cfg(test)]
#[path = "cf_records_test.rs"]
mod cf_records_test;
