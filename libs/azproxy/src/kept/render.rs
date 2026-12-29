//! One render: the app is asked as a visitor without a name asks, its answer is judged, packed and put into the memory.

use std::{path::Path, sync::Arc, time::Instant};

use super::{
    ask::{languages_text, Class},
    copy::{self, Copy, Doubt, Kind, Made, Not, Varies},
    near::{self, Near, Network},
    pick::{adds, links},
    rules::{Again, Plan, Rules, Says},
    why::Why,
    End, Id, Kept, NoRoom,
};
use crate::{
    limits::{seed_of, spread},
    site::Site,
};

/// Who gave an answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    App,
    /// The runner, or the proxy itself: the app did not get the request, or its answer is none of this page.
    Runner,
    /// Nobody: the app had the request until its time was over, and its process was ended for it.
    OverTime,
}

/// The whole answer of the app, head and body, as the relay writes it for a visitor.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub bytes: Vec<u8>,
    /// It did not break off, and it fits in the most bytes that were asked for.
    pub whole: bool,
    /// There is a page behind it only when it is from the app.
    pub by: By,
    /// The headers that the proxy put after the ones of the app.
    pub added: Vec<(String, String)>,
    /// Why it was not read to its end: the head said already that it is no page to keep, or it is too large.
    pub why: Option<Not>,
}

/// Who can ask the app of a site.
pub trait App: Send + Sync {
    /// Whether the app of `site` answers this address for everybody: no file that the proxy gives itself, nothing that is denied or redirected.
    fn is_page(&self, site: &Arc<Site>, text: &str) -> bool;
    /// Asks the version `site`; at most `most` bytes of the answer are wanted.
    fn ask(&self, site: &Arc<Site>, request: &azrun::http::Request, secure: bool, most: usize) -> Answer;
    /// The other servers that may have a page already; `None` when there are none, or when another server asks.
    fn network(&self) -> Option<&dyn Network> {
        None
    }
}

/// The name that the renderer gives itself. It says `Mobile` for the pages that phones get.
#[must_use]
pub fn user_agent(phone: bool) -> String {
    let version = env!("CARGO_PKG_VERSION");
    if phone {
        format!("Mozilla/5.0 (Linux; Android 14; Mobile) azproxy/{version}")
    } else {
        format!("Mozilla/5.0 (X11; Linux x86_64) azproxy/{version}")
    }
}

/// The request for a page: nothing of any visitor is in it.
#[must_use]
pub fn request(host: &str, text: &str, class: Class) -> azrun::http::Request {
    let mut languages = String::new();
    for (at, tag) in languages_text(&class.language).split(',').filter(|tag| !tag.is_empty()).enumerate() {
        languages.push_str(&if at == 0 { tag.to_string() } else { format!(",{tag};q=0.{}", 9usize.saturating_sub(at - 1).max(1)) });
    }
    request_in(host, text, class, &languages)
}

/// [`request`] with any list of languages; empty for none.
#[must_use]
pub fn request_in(host: &str, text: &str, class: Class, languages: &str) -> azrun::http::Request {
    let authority = if class.door.port == 0 { host.to_string() } else { format!("{host}:{}", class.door.port) };
    let mut headers = vec![
        ("Host".to_string(), authority),
        ("User-Agent".to_string(), user_agent(class.phone)),
        ("Accept".to_string(), "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_string()),
    ];
    if !languages.is_empty() {
        headers.push(("Accept-Language".to_string(), languages.to_string()));
    }
    azrun::http::Request { method: "GET".to_string(), target: text.to_string(), version: "HTTP/1.1".to_string(), headers }
}

/// The clocks of a render.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    /// Seconds since 1970.
    pub now: u64,
    /// Milliseconds on the clock of the process.
    pub now_ms: u64,
}

/// Who waits for a render, and so how much time there is to make the page small.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Haste {
    /// A visitor who has asked.
    Visitor,
    /// Nobody: an old copy is given meanwhile.
    Nobody,
    /// A deploy, which has minutes.
    Deploy,
}

impl Haste {
    /// The quality of br: 5 packs a page in a few milliseconds, 11 needs a hundred times as long for a sixth less.
    fn quality(self, bytes: usize) -> u32 {
        match self {
            Haste::Visitor => 5,
            Haste::Deploy if bytes <= 512 * 1024 => 11,
            Haste::Nobody | Haste::Deploy => 9,
        }
    }

    /// The quality for a page that came out as it was before: it stays, so the time for the best quality is spent on it once, when nobody waits.
    fn quality_again(self, bytes: usize) -> u32 {
        match self {
            Haste::Visitor => Haste::Visitor.quality(bytes),
            Haste::Nobody | Haste::Deploy => Haste::Deploy.quality(bytes),
        }
    }
}

/// What is known of a render when it is over.
#[derive(Clone, Debug)]
pub struct Rendered {
    pub end: End,
    /// Why the page is not kept, for the report of a deploy.
    pub not: Option<String>,
    pub took_ms: u64,
}

/// The class of a visitor like `wants`, as far as pages differ by `varies`.
pub(super) fn class_for(id: &Id, wants: Class, varies: Varies) -> Class {
    Class { door: id.door, phone: wants.phone && varies.phone, language: if varies.language { wants.language } else { [0; 24] } }
}

/// Makes the page `id` for a visitor like `wants`, or gets it from the server that has it, and puts it into the memory. The caller holds the
/// flight of the page.
///
/// A page that is not known yet is asked for as somebody with a computer and no language, whoever wants it: an app that shows phones another
/// page and does not say so must not have the phone's page kept for everybody. When the answer says that it differs, it is asked for again.
pub fn page(kept: &Kept, app: &dyn App, id: &Id, wants: Class, haste: Haste, times: Times) -> Rendered {
    let began = Instant::now();
    let came = match near::look(kept, app, id, wants, haste, times) {
        Near::Copy(copy) => Some(End::Kept(copy)),
        Near::Passes(copy) => Some(End::Passes(copy)),
        Near::No => None,
    };
    if let Some(end) = came {
        return Rendered { end, not: None, took_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX) };
    }
    let differs = kept.differs(&id.root);
    let known = kept.varies(id);
    let class = class_for(id, wants, Varies { phone: known.phone || differs.phone, language: known.language || differs.language });
    let first = one(kept, app, id, class, haste, times);
    if !matches!(first.end, End::Kept(_)) {
        return first;
    }
    let class_now = class_for(id, wants, kept.varies(id));
    if class_now == class {
        return first;
    }
    let second = one(kept, app, id, class_now, haste, Times { now_ms: times.now_ms.saturating_add(first.took_ms), ..times });
    Rendered { took_ms: first.took_ms.saturating_add(second.took_ms), ..second }
}

fn one(kept: &Kept, app: &dyn App, id: &Id, class: Class, haste: Haste, times: Times) -> Rendered {
    let began = Instant::now();
    let ended = |end: End, not: Option<String>| Rendered { end, not, took_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX) };
    let (path, query) = id.text.split_once('?').unwrap_or((&id.text, ""));
    let none = |why: Why| ended(End::Private(why.clone()), Some(why.to_string()));
    let (plan, says) = match kept.keeps(&id.root, path, query) {
        Ok(found) => found,
        Err(why) => {
            // Without this a copy from the time when it was a page would be due for ever.
            kept.no_page(id);
            return none(why);
        }
    };
    let (Some(site), Some(rules)) = (kept.site(&id.root), kept.rules(&id.root)) else { return none(Why::Settings) };
    if !app.is_page(&site, &id.text) {
        return none(Why::NotOfTheApp);
    }
    let tick = kept.started(id, class, times.now_ms);
    let answer = app.ask(&site, &request(&kept.host(), &id.text, class), class.door.secure, rules.most_entry);
    let before = kept.before(id, class);
    let read = match (answer.by, answer.whole) {
        (By::Runner, _) => Err(Not::failed("the app does not run")),
        (By::OverTime, _) => {
            let why = "the app did not answer in time";
            kept.failed(id, class, why, times.now_ms);
            return ended(End::OverTime, Some(why.to_string()));
        }
        (By::App, false) => Err(answer.why.clone().unwrap_or_else(|| Not::failed("the app sent no whole answer"))),
        (By::App, true) => copy::read(&answer.bytes, &answer.added, &rules.cookies).and_then(|parts| {
            let cut = parts.content_type.starts_with("text/html") && before.as_ref().is_some_and(|before| copy::breaks_off(&before.parts.plain, &parts.plain));
            if cut { Err(Not::Doubt(Box::new(Doubt { parts, has_length: true }))) } else { Ok(parts) }
        }),
    };
    let read = match read {
        Err(Not::Doubt(doubt)) => judge(kept, id, class, *doubt),
        read => read,
    };
    let not = match read {
        Ok(parts) => match keep(kept, id, class, parts, tick, haste, times, (&rules, plan, says)) {
            Ok(copy) => return ended(End::Kept(copy), None),
            Err(NoRoom::TooLarge) => Not::Private(Why::TooLarge),
            // A copy of before goes too: it would get older and older.
            Err(NoRoom::Full(copy)) => {
                kept.take_away(id, class, Some(Why::NoRoom), (times.now, tick));
                return ended(End::Passes(copy), Some(Why::NoRoom.to_string()));
            }
            Err(NoRoom::Gone) => Not::failed("its version is gone"),
        },
        Err(not) => not,
    };
    let sentence = not.sentence();
    let end = match not {
        Not::Failed { why, public } => {
            kept.failed(id, class, &why, times.now_ms);
            // The words of an app that fails are for everybody who asked only when nothing in them is for one of them.
            End::Failed { answer: if public { Arc::from(answer.bytes) } else { Arc::default() }, why }
        }
        Not::Other { public: true, .. } => {
            kept.take_away(id, class, None, (times.now, tick));
            End::Public(Arc::from(answer.bytes))
        }
        Not::Other { public: false, .. } => {
            kept.take_away(id, class, Some(Why::EachInAnotherWay), (times.now, tick));
            End::Private(Why::EachInAnotherWay)
        }
        Not::Private(why) => {
            kept.take_away(id, class, Some(why.clone()), (times.now, tick));
            End::Private(why)
        }
        Not::Doubt(_) => {
            kept.take_away(id, class, Some(Why::NoLength), (times.now, tick));
            End::Private(Why::NoLength)
        }
    };
    ended(end, Some(sentence))
}

/// A page that may have been cut. With nothing in its place each visitor asks the app, which is what he would do without a memory. A good
/// copy stays at first; when it comes like that several times in a row, then this is how the page is now, and the copy does not stand in its
/// way for ever.
fn judge(kept: &Kept, id: &Id, class: Class, doubt: Doubt) -> Result<copy::Parts, Not> {
    // A copy for any visitor counts: one that breaks off in a new language must not take the good ones of the others away.
    if !kept.has_page(id) {
        return Err(Not::Private(Why::NoLength));
    }
    match (kept.doubted(id, class), doubt.has_length) {
        (false, _) => Err(Not::failed("the page may have been cut on its way")),
        (true, true) => Ok(doubt.parts),
        (true, false) => Err(Not::Private(Why::NoLength)),
    }
}

/// Notes the addresses that a page links to, and the files that it loads.
pub(super) fn learn(kept: &Kept, id: &Id, parts: &copy::Parts, says: Says) {
    if parts.content_type.starts_with("text/html") {
        if let Ok(html) = std::str::from_utf8(&parts.plain) {
            let found = links(&kept.host(), &id.text, html);
            let (path, own) = id.text.split_once('?').unwrap_or((&id.text, ""));
            // What the page of an address that only visitors speak for repeats of it was said by them, and not by the site.
            let of_visitors = match says {
                Says::Visitors => own,
                Says::Site | Says::Owner => "",
            };
            let mut pages: Vec<_> = found.pages.iter().filter_map(|(by, link)| adds(of_visitors, link).map(|link| (*by, link))).collect();
            match says {
                // A path in such a page may be one that a visitor put into its query.
                Says::Visitors => {}
                Says::Site | Says::Owner => pages.extend(found.pages.iter().filter(|(_, link)| !link.contains('?')).cloned()),
            }
            let is_here = |link: &str| link.split('?').next() == Some(path);
            let left_alone: Vec<String> = found.left_alone.iter().filter_map(|link| adds(if is_here(link) { own } else { "" }, link)).collect();
            kept.learn_links(&id.root, &pages);
            kept.learn_left_alone(&id.root, &left_alone);
            kept.learn_files(&id.root, found.files);
        }
    }
}

/// Puts what the app answered into the memory.
#[allow(clippy::too_many_arguments)]
fn keep(kept: &Kept, id: &Id, class: Class, mut parts: copy::Parts, tick: u64, haste: Haste, times: Times, (rules, plan, says): (&Rules, Plan, Says)) -> Result<Arc<Copy>, NoRoom> {
    let differs = kept.differs(&id.root);
    parts.varies = Varies { phone: parts.varies.phone || differs.phone, language: parts.varies.language || differs.language };
    let before = kept.before(id, class);
    let changed = before.as_ref().is_none_or(|before| !parts.same_as(before));
    let bytes = parts.plain.len();
    let quality = if changed { haste.quality(bytes) } else { haste.quality_again(bytes) };
    if quality > parts.quality {
        parts.pack(quality);
    }
    let reads = kept.reads(id, class, kept.marks.read_since(tick));
    let (due, gone) = match plan.again {
        Again::Every(seconds) => {
            // Up to a fifth earlier than the rule says, so that pages that were made together are not made again together.
            let due = times.now.saturating_add(spread(seconds, seed_of(Path::new(&*id.text), times.now)).min(seconds).max(1));
            (due, due.saturating_add(rules.given_for(plan.again)))
        }
        Again::Deploy | Again::Never => (u64::MAX, u64::MAX),
    };
    learn(kept, id, &parts, says);
    let varies = parts.varies;
    let copy = parts.copy(class, Kind::Page, Made { at: times.now, due, gone, tick, reads, on_write: plan.on_write, says: if kept.is_listed(id) { Says::Owner } else { says } });
    if let Some(before) = &before {
        copy.follows(before);
    }
    kept.store(id, varies, copy, changed)
}

#[cfg(test)]
#[path = "render_test.rs"]
mod tests;
