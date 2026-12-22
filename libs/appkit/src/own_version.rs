//! The title of this device's version of a document that another device changed meanwhile (feature `azul`).
//!
//! `safe_write` never writes over another device's file: the text of this device becomes a document of its own, and there are two with one
//! title. The own one gets a title that says where it is from and when: "Budget (from Laptop, 14:05)". One rule for every document app.

use crate::l10n::{t_args, Arg};

/// The most letters of a device's name in a title.
const DEVICE_CHARS: usize = 24;

/// The name of this device as a person knows it; empty when the system has none.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[must_use]
pub fn device() -> String {
    device_of(sysinfo::System::host_name().unwrap_or_default().as_str())
}

/// A phone tells no app its name: the time alone says which version it is.
#[cfg(any(target_os = "android", target_os = "ios"))]
#[must_use]
pub fn device() -> String {
    device_of("")
}

/// A host's name without its domain, at most [`DEVICE_CHARS`] letters.
fn device_of(host: &str) -> String {
    let name = host.split('.').next().unwrap_or("").trim();
    if name.eq_ignore_ascii_case("localhost") {
        return String::new();
    }
    name.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>' | '(' | ')')).take(DEVICE_CHARS).collect()
}

/// Where and when, for the title of the own version made now: "from Laptop, 14:05", and "14:05" on a device without a name.
#[must_use]
pub fn mark_now() -> String {
    mark(&device(), &chrono::Local::now().format("%H:%M").to_string())
}

fn mark(device: &str, time: &str) -> String {
    if device.is_empty() {
        time.to_string()
    } else {
        t_args("kit-own-version", &[("device", Arg::from(device)), ("time", Arg::from(time))])
    }
}

/// `title` with `mark` behind it. A mark with a device that is there already, from a time before, is replaced.
#[must_use]
pub fn titled(title: &str, mark: &str) -> String {
    format!("{} ({mark})", without_mark(title))
}

/// How a mark with a device begins, in every language of the kit (`kit-own-version`): a title may come from a device with another one.
const FROM: [&str; 2] = ["from ", "von "];

/// The mark at the end of `title` when it names a device: "from Laptop, 14:05". A bracket of the person's own is none, not one with a time either.
#[must_use]
pub fn mark_of(title: &str) -> Option<&str> {
    let is_time = |word: &str| {
        let bytes = word.as_bytes();
        bytes.len() == 5 && bytes[2] == b':' && [0, 1, 3, 4].iter().all(|&i| bytes[i].is_ascii_digit())
    };
    let (_, inside) = title.strip_suffix(')')?.rsplit_once(" (")?;
    let (from, time) = inside.rsplit_once(", ")?;
    (is_time(time) && FROM.iter().any(|word| from.starts_with(word))).then_some(inside)
}

/// `title` without the mark that names a device. An export has this one, and everything else that goes to other people: the name of the
/// device is for the person's own lists.
#[must_use]
pub fn without_mark(title: &str) -> &str {
    mark_of(title).map_or(title, |mark| &title[..title.len() - mark.len() - " ()".len()])
}

/// What the person typed over a title with `mark`, as the title they mean: the mark is no part of it, wherever they wrote.
#[must_use]
pub fn typed(text: &str, mark: &str) -> String {
    match text.split_once(format!("({mark})").as_str()) {
        Some((before, after)) => format!("{} {}", before.trim(), after.trim()).trim().to_string(),
        None => text.trim().to_string(),
    }
}

/// Whether `own` ([`titled`]) is the title of an own version of the document `title`. When it is not, the person gave the document another
/// title since.
#[must_use]
pub fn is_of(own: &str, title: &str) -> bool {
    own == title || own.rsplit_once(" (").is_some_and(|(before, _)| before == without_mark(title))
}

/// The title the own version of the document `title` gets now.
#[must_use]
pub fn title_now(title: &str) -> String {
    titled(title, &mark_now())
}

#[cfg(test)]
#[path = "own_version_test.rs"]
mod own_version_test;
