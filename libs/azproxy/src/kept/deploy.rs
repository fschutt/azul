//! The pages of a new version are made before it goes live, so that its first visitor finds them ready and nobody sees a site that is waking
//! up.
//!
//! The loop of the site asks [`Kept::may_go_live`] before it switches. A version with an app that has pages to make is held back: the runner
//! starts it beside the live one, [`prepare`] makes its pages, and then the loop switches. It goes live without them when its app does not
//! start or when the time is over; what is missing is made for the first visitor who asks. The first version of a site is not held back,
//! because nothing else could answer meanwhile.
//!
//! **Which pages.** The ones that the publisher names. When he leaves the choice to the server: the front page, the links of its menu, its
//! other links (the newest posts), the feed, and the sitemap, the newest first, up to the most that the rules allow. [`Report`] says for each
//! of them where it was found and what became of it.

use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    sync::{atomic::Ordering, Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use serde_json::{json, Value};

use super::{
    ask::{address, Class, Door},
    copy::{self, Copy, Varies},
    pick::{self, By},
    render::{self, App, Haste, Times},
    rules::Rules,
    End, Id, Kept,
};
use crate::{shows::MOST_WAIT, site::Site};

const MOST_RENDERING: Duration = Duration::from_secs(120);
/// The most lists that a sitemap leads to.
const MOST_SITEMAPS: usize = 5;
/// The most bytes of a list of pages that are read.
const MOST_LIST: usize = 4 * 1024 * 1024;
/// The most lines of a report.
const MOST_LINES: usize = 2_500;
/// Where a site has its list of pages when its `robots.txt` names none.
static SITEMAPS: [&str; 2] = ["/sitemap.xml", "/sitemap_index.xml"];
/// Languages that a site may have besides its own, for the test whether it answers in the language of the visitor.
static LANGUAGES: [&str; 2] = ["en", "es,fr,de,it,pt,nl,pl"];

/// How far the pages of a version are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// Nobody makes them yet: the app is not ready.
    #[default]
    Waits,
    /// So many of so many are done.
    Renders { done: usize, of: usize },
    /// The version may go live.
    Done,
}

/// A version that is held back.
#[derive(Clone, Debug)]
pub struct Next {
    pub site: Arc<Site>,
    since: Instant,
}

/// What became of one page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub page: String,
    pub by: By,
    pub took_ms: u64,
    /// The bytes of its smallest form, for a page that is kept.
    pub bytes: Option<usize>,
    /// Why it is not kept.
    pub why: Option<String>,
}

/// What became of the pages of a version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub version: u64,
    pub at: u64,
    pub took_ms: u64,
    pub lines: Vec<Line>,
    /// Pages that were found and not made, because there were more than the most or the time was over.
    pub left: usize,
    /// What the pages differ by though they do not say so.
    pub differs: Vec<&'static str>,
}

impl Report {
    #[must_use]
    pub fn kept(&self) -> usize {
        self.lines.iter().filter(|line| line.bytes.is_some()).count()
    }

    /// The line for the log.
    #[must_use]
    pub fn sentence(&self) -> String {
        let missing: Vec<String> = self.lines.iter().filter_map(|line| line.why.as_ref().map(|why| format!("{} {why}", line.page))).collect();
        let shown = missing.iter().take(10).cloned().collect::<Vec<_>>().join("; ");
        let mut text = format!("pages: version {}: {} of {} made in {:.1} s", self.version, self.kept(), self.lines.len(), self.took_ms as f64 / 1000.0);
        if !shown.is_empty() {
            text.push_str(&format!("; {shown}"));
        }
        if missing.len() > 10 {
            text.push_str(&format!("; and {} more", missing.len() - 10));
        }
        if self.left > 0 {
            text.push_str(&format!("; {} more were found and not made", self.left));
        }
        if !self.differs.is_empty() {
            text.push_str(&format!("; the pages differ by the {} of the visitor and are kept for each", self.differs.join(" and the ")));
        }
        text
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let lines: Vec<Value> = self.lines.iter().map(|line| json!({ "page": line.page, "by": line.by.word(), "took_ms": line.took_ms, "bytes": line.bytes, "why": line.why })).collect();
        json!({ "format": "azproxy-pages-1", "version": self.version, "at": self.at, "took_ms": self.took_ms, "kept": self.kept(), "left": self.left, "differs": self.differs, "pages": lines })
    }

    /// Writes the report for `azproxy` and AzWorkspace to read.
    ///
    /// # Errors
    ///
    /// Why the file cannot be written.
    pub fn save(&self, file: &Path) -> Result<(), String> {
        perm::write_file(file, format!("{}\n", self.to_json()).as_bytes(), 0o600, true).map_err(|failure| failure.message)
    }
}

/// Whether the rules of a version name or pick a page at all.
fn has_pages(rules: &Rules) -> bool {
    rules.pick > 0 || !rules.listed.is_empty()
}

impl Kept {
    /// Whether `site` may go live now. `live` is the version that answers visitors, `has_runner` whether an app can start here. A version
    /// that may not is held: [`Kept::next`] names it until its pages are there. A way back to an older version (`is_back`) waits for its app
    /// and not for its pages: what visitors have now is what the owner wants to be rid of.
    pub fn may_go_live(&self, site: &Arc<Site>, live: Option<&Arc<Site>>, has_runner: bool, is_back: bool) -> bool {
        self.open(site);
        let mut inner = self.lock();
        let free = live.is_none_or(|live| live.root == site.root) || !has_runner;
        let waits = |set: &super::Set| set.rules.as_ref().is_some_and(|rules| has_pages(rules)) && set.stage != Stage::Done && !(is_back && set.ready);
        if free || !inner.set(&site.root).is_some_and(waits) {
            inner.next = None;
            return true;
        }
        let since = inner.next.as_ref().filter(|next| next.site.root == site.root).map_or_else(Instant::now, |next| next.since);
        if since.elapsed() >= MOST_WAIT {
            inner.next = None;
            inner.note(format!("pages: version {} goes live before its pages are made: its app did not answer in time", site.version));
            return true;
        }
        inner.next = Some(Next { site: Arc::clone(site), since });
        false
    }

    /// The version that is held back, with how far its pages are.
    #[must_use]
    pub fn next(&self) -> Option<(Arc<Site>, Stage)> {
        let inner = self.lock();
        let next = inner.next.as_ref()?;
        let stage = inner.set(&next.site.root).map(|set| set.stage).unwrap_or_default();
        Some((Arc::clone(&next.site), stage))
    }

    /// The version that is held back is named by nobody any more: it does not go live.
    pub fn let_go(&self, root: &[u8; 32]) {
        let mut inner = self.lock();
        if inner.next.as_ref().is_some_and(|next| next.site.root == *root) {
            inner.next = None;
            let line = "pages: the version that was made ready does not go live: nothing names it any more".to_string();
            inner.note(line);
            self.steps.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The app of a version answers now, or (`false`) will not: the version goes live without its pages then.
    pub fn app_is(&self, root: &[u8; 32], ready: bool) {
        let mut inner = self.lock();
        let is_next = inner.next.as_ref().is_some_and(|next| next.site.root == *root);
        let Some(set) = inner.set_mut(root) else { return };
        let before = (set.ready, set.stage);
        set.ready = ready;
        if !ready && set.stage == Stage::Waits {
            set.stage = Stage::Done;
        }
        // The loop of the site looks again only for a version that it holds back, and only when something is another way.
        if is_next && before != (set.ready, set.stage) {
            self.steps.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Nobody can make the pages of a version that was claimed: it goes live without them.
    pub(crate) fn give_up_pages(&self, root: &[u8; 32]) {
        self.at_stage(root, Stage::Done);
    }

    /// Whether the time of the version that is held back is over: the loop of the site looks again then.
    #[must_use]
    pub fn is_overdue(&self) -> bool {
        self.lock().next.as_ref().is_some_and(|next| next.since.elapsed() >= MOST_WAIT)
    }

    /// A number that is another one after each step of a version that is held back, for the loop of the site to look again.
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }

    /// A version whose app is ready and whose pages nobody makes yet, the one that is held back first. Whoever gets it makes them.
    pub(crate) fn claim_pages(&self) -> Option<Arc<Site>> {
        let mut inner = self.lock();
        let next = inner.next.as_ref().map(|next| next.site.root);
        let live = inner.live;
        for root in [next, live].into_iter().flatten() {
            let Some(set) = inner.set_mut(&root).filter(|set| set.ready && set.stage == Stage::Waits) else { continue };
            if set.rules.as_ref().is_some_and(|rules| has_pages(rules)) {
                set.stage = Stage::Renders { done: 0, of: 0 };
                return Some(Arc::clone(&set.site));
            }
            set.stage = Stage::Done;
        }
        None
    }

    fn at_stage(&self, root: &[u8; 32], stage: Stage) {
        if let Some(set) = self.lock().set_mut(root) {
            set.stage = stage;
        }
        if stage == Stage::Done {
            self.steps.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether anybody is still shown the version or waits for it.
    fn is_shown(&self, root: &[u8; 32]) -> bool {
        let inner = self.lock();
        inner.live == Some(*root) || inner.next.as_ref().is_some_and(|next| next.site.root == *root)
    }
}

/// What a deploy asks with.
pub struct Setup<'a> {
    pub app: &'a dyn App,
    pub door: Door,
    /// The renders at the same moment.
    pub hands: usize,
    pub clock: &'a (dyn Fn() -> Times + Sync),
}

/// The pages that wait for their turn.
struct Found {
    waiting: VecDeque<(By, Arc<str>)>,
    seen: HashSet<Arc<str>>,
    /// The pages that were given out.
    begun: usize,
    left: usize,
}

struct Work<'a> {
    kept: &'a Kept,
    site: &'a Arc<Site>,
    rules: Arc<Rules>,
    /// The most pages that are made.
    most: usize,
    setup: &'a Setup<'a>,
    until: Instant,
    found: Mutex<Found>,
    lines: Mutex<Vec<Line>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Work<'_> {
    fn time_is_over(&self) -> bool {
        Instant::now() >= self.until || !self.kept.is_shown(&self.site.root)
    }

    /// Puts pages in the line, each once. A page that the rules do not keep is named in the report when the publisher asked for it.
    fn add(&self, pages: impl IntoIterator<Item = (By, String)>) {
        let mut text = String::new();
        for (by, page) in pages {
            let (path, query) = page.split_once('?').unwrap_or((&page, ""));
            if !address(&self.rules.ignored, path, query, &mut text) {
                continue;
            }
            let (path, query) = text.split_once('?').unwrap_or((&text, ""));
            if let Err(why) = self.kept.keeps(&self.site.root, path, query) {
                if by == By::Listed {
                    self.line(Line { page: text.clone(), by, took_ms: 0, bytes: None, why: Some(why.to_string()) });
                }
                continue;
            }
            let mut found = lock(&self.found);
            let page: Arc<str> = Arc::from(text.as_str());
            if !found.seen.insert(Arc::clone(&page)) {
                continue;
            }
            if found.seen.len() > self.most {
                found.left += 1;
            } else {
                found.waiting.push_back((by, page));
            }
        }
    }

    fn line(&self, line: Line) {
        let mut lines = lock(&self.lines);
        if lines.len() < MOST_LINES {
            lines.push(line);
        }
    }

    /// Makes one page, unless it is there (from the disk, or for a visitor).
    fn make(&self, by: By, page: &Arc<str>) -> Option<Arc<Copy>> {
        let id = Id { root: self.site.root, text: Arc::clone(page), door: self.setup.door };
        let class = Class { door: id.door, ..Class::default() };
        // What visitors ask for keeps its place because of them, and not for ever.
        if by != By::Visitors {
            self.kept.add_listed(&id.root, page);
        }
        let there = self.kept.before(&id, class).filter(|copy| !copy.is_old());
        let (copy, took_ms, why) = match (there, self.kept.flights().begin(&id)) {
            (Some(copy), _) => (Some(copy), 0, None),
            // A visitor's request makes it just now.
            (None, None) => return None,
            (None, Some(lead)) => {
                let rendered = render::page(self.kept, self.setup.app, &id, class, Haste::Deploy, (self.setup.clock)());
                lead.end(rendered.end.clone());
                (if let End::Kept(copy) = rendered.end { Some(copy) } else { None }, rendered.took_ms, rendered.not)
            }
        };
        let smallest = copy.as_ref().map(|copy| [Some(&copy.parts.plain), copy.parts.br.as_ref(), copy.parts.gzip.as_ref()].into_iter().flatten().map(|body| body.len()).min().unwrap_or(0));
        self.line(Line { page: page.to_string(), by, took_ms, bytes: smallest, why });
        copy
    }

    /// The pages that wait, until none is left or the time is over.
    fn work(&self) {
        while !self.time_is_over() {
            let next = {
                let mut found = lock(&self.found);
                let next = found.waiting.pop_front();
                found.begun += usize::from(next.is_some());
                next
            };
            let Some((by, page)) = next else { return };
            self.make(by, &page);
            let found = lock(&self.found);
            let done = found.begun;
            let of = done + found.waiting.len();
            drop(found);
            self.kept.at_stage(&self.site.root, Stage::Renders { done, of });
        }
    }

    /// A list or a second look at a page: asked for as a page is, and not kept.
    fn look(&self, text: &str, phone: bool, languages: &str) -> Option<Vec<u8>> {
        if !self.setup.app.is_page(self.site, text) {
            return None;
        }
        let class = Class { door: self.setup.door, phone, ..Class::default() };
        let request = render::request_in(&self.kept.host(), text, class, languages);
        let answer = self.setup.app.ask(self.site, &request, self.setup.door.secure, MOST_LIST);
        let (head, body) = copy::body_of(&answer.bytes).filter(|_| answer.whole && answer.by == render::By::App)?;
        head.starts_with(b"HTTP/1.1 200").then(|| body.to_vec())
    }

    /// The front page once more, for a phone and in other languages: an app that answers in another way and does not say so in `Vary` would
    /// have the page of one visitor shown to all others.
    fn differs(&self, front: &Copy) -> (Varies, Vec<&'static str>) {
        let Some(again) = self.look("/", false, "").map(|body| still(&body)) else { return (Varies::default(), Vec::new()) };
        // A page that is another one each time says nothing.
        if again != still(&front.parts.plain) {
            return (Varies::default(), Vec::new());
        }
        let other = |phone: bool, languages: &str| !self.time_is_over() && self.look("/", phone, languages).is_some_and(|body| still(&body) != again);
        let varies = Varies { phone: other(true, ""), language: LANGUAGES.iter().any(|languages| other(false, languages)) };
        (varies, [(varies.phone, "phone"), (varies.language, "language")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect())
    }

    /// The pages of the sitemap, the newest first.
    fn sitemap(&self) -> Vec<String> {
        let host = self.kept.host();
        let read = |text: &str| self.look(text, false, "").and_then(|body| String::from_utf8(body).ok()).map(|xml| pick::sitemap(&host, &xml));
        let named = self.look("/robots.txt", false, "").map(|body| pick::sitemaps(&host, &String::from_utf8_lossy(&body))).unwrap_or_default();
        for name in named.iter().map(String::as_str).chain(SITEMAPS) {
            let Some((mut pages, lists)) = read(name) else { continue };
            for list in lists.iter().take(MOST_SITEMAPS) {
                if !self.time_is_over() {
                    pages.extend(read(list).map(|(pages, _)| pages).unwrap_or_default());
                }
            }
            if !pages.is_empty() {
                return pages;
            }
        }
        Vec::new()
    }
}

/// A page without its numbers: a time, a counter or a random value in it is no difference.
fn still(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    for word in body.split_inclusive(|byte| !byte.is_ascii_alphanumeric()) {
        let (text, end) = if word.last().is_some_and(u8::is_ascii_alphanumeric) { (word, &[][..]) } else { word.split_at(word.len() - 1) };
        let random = text.iter().any(u8::is_ascii_digit);
        out.extend_from_slice(if random { b"0" } else { text });
        out.extend_from_slice(end);
    }
    out
}

/// Makes the pages of `site`, which the caller got from [`Kept::claim_pages`], and lets it go live.
pub fn prepare(kept: &Kept, site: &Arc<Site>, setup: &Setup<'_>) -> Report {
    let began = Instant::now();
    let mut report = Report { version: site.version, at: (setup.clock)().now, ..Report::default() };
    if let Some(rules) = kept.rules(&site.root) {
        let picks = rules.pick > 0;
        let listed: Vec<(By, String)> = rules.listed.iter().map(|page| (By::Listed, page.clone())).collect();
        // What many ask for in the version that is live is there in the new one before it is.
        let popular = kept.popular_for(&site.root, report.at);
        let most = rules.pick.max(rules.listed.len()).saturating_add(popular.len());
        let work = Work { kept, site, rules, most, setup, until: began + MOST_RENDERING, found: Mutex::new(Found { waiting: VecDeque::new(), seen: HashSet::new(), begun: 0, left: 0 }), lines: Mutex::new(Vec::new()) };
        // The names of the queries that the publisher wrote make pages before anybody links to them.
        kept.learn_links(&site.root, &listed);
        work.add(listed);
        work.add(popular.into_iter().map(|page| (By::Visitors, page.to_string())));
        if picks {
            let front: Arc<str> = Arc::from("/");
            work.add([(By::Front, "/".to_string())]);
            let there = {
                let mut found = lock(&work.found);
                let at = found.waiting.iter().position(|(_, page)| *page == front);
                at.and_then(|at| found.waiting.remove(at)).map(|(by, _)| by)
            };
            if let Some(copy) = there.and_then(|by| work.make(by, &front)) {
                let (varies, names) = work.differs(&copy);
                if varies != Varies::default() {
                    kept.set_differs(&site.root, varies);
                    report.differs = names;
                }
                let html = String::from_utf8_lossy(&copy.parts.plain).into_owned();
                work.add(pick::links(&kept.host(), "/", &html).pages);
            }
            let of_sitemap: Vec<(By, String)> = work.sitemap().into_iter().map(|page| (By::Sitemap, page)).collect();
            kept.learn_links(&site.root, &of_sitemap);
            work.add(of_sitemap);
        }
        // A page that this program has a fault with ends one of the hands; the pages that are left are made when somebody asks for them.
        let hand = || crate::fault::hold(&azlin_contain::Wall::new(), "a part of the pages made ahead", || work.work());
        std::thread::scope(|scope| {
            for _ in 1..setup.hands.max(1) {
                // drop: a system that gives no thread makes it slower, not impossible: this one works in any case.
                let _ = std::thread::Builder::new().name("azproxy-pages".to_string()).spawn_scoped(scope, hand);
            }
            hand();
        });
        let found = lock(&work.found);
        report.left = found.left + found.waiting.len();
        drop(found);
        report.lines = work.lines.into_inner().unwrap_or_else(PoisonError::into_inner);
        report.lines.sort_by(|a, b| (a.by, &a.page).cmp(&(b.by, &b.page)));
    }
    report.took_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
    kept.at_stage(&site.root, Stage::Done);
    kept.note(report.sentence());
    report
}

#[cfg(test)]
#[path = "deploy_test.rs"]
mod tests;
