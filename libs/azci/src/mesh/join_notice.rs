//! What the window tells about a request to join: the system notification and its text, and which of the open requests were told
//! already. The window reads the requests that a serving machine mirrors into the mesh folder (`azci node requests` reads the same),
//! posts one notification for each new request, and withdraws it when the request is answered or expired. The notification has no
//! button for accept or refuse: a click opens the window, where both screens are compared.
//!
//! A headless founder (`azci mesh serve` without a window) posts none; `azci node requests` is its way.

use std::collections::HashSet;

use serde_json::Value;

/// The longest a name is in a notification.
pub const MAX_NAME: usize = 40;

/// One notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// `azci-join-` and the first 12 hex digits of the id of the machine: a second post with it replaces the first.
    pub id: String,
    pub title: String,
    pub body: String,
}

/// A name that is safe to show: control characters removed, at most [`MAX_NAME`] characters; `machine` when nothing is left.
pub fn clean(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "machine".to_string()
    } else {
        cleaned
    }
}

/// The id of the notification of a request (the request's `id`, 64 hex digits): `azci-join-` and its first 12; `None` for an id that is
/// no hex.
pub fn id_of(request: &Value) -> Option<String> {
    let id = request.get("id").and_then(Value::as_str)?;
    let head: String = id.chars().take(12).collect();
    (head.len() == 12 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("azci-join-{head}"))
}

/// The notification of a request: the title `<name> runner wants to join the mesh`, and the body with the code and the fingerprint.
pub fn notice(request: &Value) -> Option<Notice> {
    let id = id_of(request)?;
    let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    Some(Notice {
        id,
        title: format!("{} runner wants to join the mesh", clean(&text("name"))),
        body: format!("Code {}, fingerprint {}. Open AzCI to compare both screens.", clean(&text("code")), clean(&text("fp"))),
    })
}

/// What to do with the open requests now: the notifications to post (requests not told yet) and the ids to withdraw (told before, no
/// longer open). `told` is the window's memory and is updated.
pub fn plan(open: &[Value], told: &mut HashSet<String>) -> (Vec<Notice>, Vec<String>) {
    let mut post = Vec::new();
    let mut now: HashSet<String> = HashSet::new();
    for request in open {
        let Some(notice) = notice(request) else { continue };
        now.insert(notice.id.clone());
        if told.insert(notice.id.clone()) {
            post.push(notice);
        }
    }
    let mut withdraw: Vec<String> = told.iter().filter(|id| !now.contains(*id)).cloned().collect();
    withdraw.sort();
    for id in &withdraw {
        told.remove(id);
    }
    (post, withdraw)
}

#[cfg(test)]
#[path = "join_notice_test.rs"]
mod tests;
