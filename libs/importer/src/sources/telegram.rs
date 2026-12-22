//! Telegram Desktop's export in the machine-readable form: `result.json` for the whole account or one chat, and folders of files.

use azul_appkit::job::Stop;
use azcontacts_core::contact::{Contact, Labeled};
use chrono::NaiveDateTime;
use serde::Deserialize;
use serde_json::Value;

use super::{big_json, chat::{self, Message}, file_item, str_of, Reader};
use crate::{
    clean::{self, folder},
    html::{address, escape},
    limits::MAX_HISTORY_WEIGHT,
    model::{ContactItem, Service, Why},
};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Export {
    contacts: Option<People>,
    chats: Option<Chats>,
    left_chats: Option<Chats>,
    /// An export of one chat is the chat itself.
    name: Option<String>,
    id: Option<Value>,
    messages: Option<Messages>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct People {
    list: Vec<Person>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Person {
    first_name: Option<String>,
    last_name: Option<String>,
    phone_number: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Chats {
    list: Vec<Chat>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Chat {
    name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<Value>,
    messages: Messages,
}

/// The messages of a chat, each turned into its text as it is read: the fields of a whole history would not fit into memory.
#[derive(Debug, Default)]
struct Messages {
    list: Vec<Light>,
    undated: usize,
}

/// A message as text, and the files it names.
#[derive(Debug)]
struct Light {
    at: NaiveDateTime,
    from: String,
    blocks: Vec<String>,
    /// The places in `blocks` that are the name of a file, with its path in the export.
    files: Vec<(usize, String)>,
}

impl<'de> Deserialize<'de> for Messages {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Each;
        impl<'de> serde::de::Visitor<'de> for Each {
            type Value = Messages;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a list of messages")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Messages, A::Error> {
                let mut all = Messages::default();
                while let Some(m) = seq.next_element::<Msg>()? {
                    match light(m) {
                        Some(message) => all.list.push(message),
                        None => all.undated += 1,
                    }
                }
                Ok(all)
            }
        }
        deserializer.deserialize_seq(Each)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Msg {
    #[serde(rename = "type")]
    kind: Option<String>,
    date: Option<String>,
    from: Option<String>,
    actor: Option<String>,
    action: Option<String>,
    title: Option<String>,
    text: Value,
    photo: Option<String>,
    file: Option<String>,
    sticker_emoji: Option<String>,
    forwarded_from: Option<String>,
    location_information: Option<Value>,
    contact_information: Option<Value>,
    poll: Option<Value>,
    reactions: Option<Vec<Value>>,
}

/// A message's text with its marks: a string, or a list of strings and marked pieces.
fn rich(text: &Value) -> String {
    let piece = |v: &Value| -> String {
        let said = v.as_str().unwrap_or_else(|| str_of(v, "text"));
        let plain = escape(&clean::text(said));
        if said.trim().is_empty() {
            return plain;
        }
        // a mark must touch its words
        let marked = |mark: &str| {
            let core = plain.trim();
            let (head, tail) = plain.split_once(core).unwrap_or(("", ""));
            if core.contains('\n') {
                plain.clone()
            } else {
                format!("{head}{mark}{core}{mark}{tail}")
            }
        };
        match str_of(v, "type") {
            "bold" => marked("**"),
            "italic" => marked("*"),
            "strikethrough" => marked("~~"),
            "text_link" => format!("[{}]({})", plain.trim(), address(str_of(v, "href"))),
            _ => plain,
        }
    };
    let joined = match text {
        Value::Array(parts) => parts.iter().map(piece).collect::<String>(),
        v => piece(v),
    };
    joined.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

pub(super) fn history(r: &mut Reader<'_>, index: usize) -> Result<(), Stop> {
    let path = r.entry(index).path.clone();
    let Some(export) = big_json::<Export>(r, index, MAX_HISTORY_WEIGHT)? else { return Ok(()) };
    let mut people = 0;
    for person in export.contacts.into_iter().flat_map(|c| c.list) {
        let contact = Contact {
            given: clean::line(person.first_name.as_deref().unwrap_or_default(), 200),
            family: clean::line(person.last_name.as_deref().unwrap_or_default(), 200),
            phones: person.phone_number.iter().filter(|p| !p.trim().is_empty()).map(|p| Labeled::new("mobile", p.trim())).collect(),
            ..Contact::default()
        };
        if contact.given.is_empty() && contact.family.is_empty() && contact.phones.is_empty() {
            people += 1;
            continue;
        }
        r.found.contacts.push(ContactItem { service: Service::Telegram, contact });
    }
    r.leave_many("Telegram", Why::Empty, people);
    let mut chats: Vec<Chat> = export.chats.into_iter().chain(export.left_chats).flat_map(|c| c.list).collect();
    if let Some(messages) = export.messages {
        chats.push(Chat { name: export.name, kind: None, id: export.id, messages });
    }
    if chats.is_empty() && r.found.contacts.is_empty() {
        r.leave(&path, Why::Empty);
    }
    let dir = folder(&path).to_string();
    let files: std::collections::HashMap<String, usize> = r.free().into_iter().map(|i| (r.entry(i).path.clone(), i)).collect();
    for (n, one) in chats.into_iter().enumerate() {
        r.token.check()?;
        let name = match one.name.as_deref().map(|n| clean::line(n, 200)).filter(|n| !n.is_empty()) {
            Some(name) => name,
            // "Saved Messages" has a type and no name; a deleted account has neither
            None => one.kind.as_deref().map(|k| k.replace('_', " ")).unwrap_or_else(|| String::from("Telegram")),
        };
        let id = one.id.as_ref().map(ToString::to_string).unwrap_or_else(|| format!("{name}/{n}"));
        messages(r, &dir, &files, &name, &id, one.messages)?;
    }
    // the history itself stays a file too, beside its media
    let item = file_item(r, index, Service::Telegram, Vec::new(), false);
    r.found.files.push(item);
    Ok(())
}

/// The text of a message; `None` for one without a date.
fn light(m: Msg) -> Option<Light> {
    let at = NaiveDateTime::parse_from_str(m.date.as_deref()?, "%Y-%m-%dT%H:%M:%S").ok()?;
    let mut blocks: Vec<String> = Vec::new();
    let mut files = Vec::new();
    let service = m.kind.as_deref() == Some("service");
    if service {
        let action = m.action.as_deref().unwrap_or_default().replace('_', " ");
        blocks.push(escape(&clean::line(&format!("{} {action} {}", m.actor.as_deref().unwrap_or_default(), m.title.as_deref().unwrap_or_default()), 500)));
    }
    if let Some(from) = &m.forwarded_from {
        blocks.push(format!("\u{2192} {}", escape(&clean::line(from, 200))));
    }
    for file in m.photo.iter().chain(&m.file) {
        files.push((blocks.len(), file.clone()));
        blocks.push(escape(&clean::line(file, 200)));
    }
    if let Some(emoji) = &m.sticker_emoji {
        blocks.push(escape(&clean::line(emoji, 20)));
    }
    if let Some(place) = &m.location_information {
        blocks.push(format!("{}, {}", place.get("latitude").unwrap_or(&Value::Null), place.get("longitude").unwrap_or(&Value::Null)));
    }
    if let Some(person) = &m.contact_information {
        blocks.push(escape(&clean::line(&format!("{} {} {}", str_of(person, "first_name"), str_of(person, "last_name"), str_of(person, "phone_number")), 300)));
    }
    if let Some(poll) = &m.poll {
        blocks.push(escape(&clean::line(str_of(poll, "question"), 1_000)));
        for answer in super::list(poll, "answers") {
            blocks.push(escape(&format!("{} ({})", clean::line(str_of(answer, "text"), 500), super::number(answer, "voters").unwrap_or(0))));
        }
    }
    let text = rich(&m.text);
    if !text.is_empty() {
        blocks.push(text);
    }
    let marks: Vec<String> = m
        .reactions
        .iter()
        .flatten()
        .map(|x| format!("{} {}", clean::line(str_of(x, "emoji"), 20), super::number(x, "count").unwrap_or(1)).trim().to_string())
        .collect();
    if !marks.is_empty() {
        blocks.push(escape(&format!("({})", marks.join(", "))));
    }
    let from = if service { String::new() } else { clean::line(m.from.as_deref().unwrap_or("?"), 200) };
    Some(Light { at, from, blocks, files })
}

fn messages(r: &mut Reader<'_>, dir: &str, files: &std::collections::HashMap<String, usize>, chat: &str, id: &str, all: Messages) -> Result<(), Stop> {
    let mut out: Vec<Message> = Vec::with_capacity(all.list.len());
    let mut missing = 0;
    let mut ticker = r.token.ticker(1024);
    for mut m in all.list {
        ticker.tick()?;
        for (place, file) in &m.files {
            let full = if dir.is_empty() { file.clone() } else { format!("{dir}/{file}") };
            match files.get(&full) {
                Some(at) => {
                    if let Some(block) = m.blocks.get_mut(*place) {
                        *block = format!("\\[{}\\]", escape(clean::base(file)));
                    }
                    if !r.is_taken(*at) {
                        let item = file_item(r, *at, Service::Telegram, vec![chat.to_string()], false);
                        r.found.files.push(item);
                    }
                }
                // "(File not included. Change data exporting settings to download.)"
                None => missing += 1,
            }
        }
        out.push(Message { at: m.at, from: m.from, text: m.blocks.join("\n\n") });
    }
    r.leave_many(&format!("Telegram: {chat}"), Why::NotInExport, missing);
    r.leave_many(&format!("Telegram: {chat}"), Why::Empty, all.undated);
    chat::pages(r, Service::Telegram, chat, id, &out);
    Ok(())
}
