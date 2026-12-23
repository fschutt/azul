//! A page that is ready to send: its head and its body in each form that a browser takes, made once when the page was made.
//!
//! [`read`] judges the answer of the app: what may be given to everybody becomes a [`Copy`]; what may not is a [`Not`] with its reason. Only
//! three lines of an answer are written for each request: the date, the age and whether the connection stays open.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};

use azul_crypto::compat::sha256;

use super::{
    ask::{Ask, Class, Wants},
    crowd::{Crowd, Visitor},
    marks::Reads,
    rules::{has_name, Says},
    why::{cookie_name, Why},
};
use crate::{h2::hpack, http::etag_matches};

/// What the memory of a page costs besides its bytes, with the count of its visitors.
const OVERHEAD: usize = 512 + std::mem::size_of::<Crowd>();
/// A body this short is sent as it is: a packed one would take as many packets.
const SHORTEST_PACKED: usize = 512;
/// The names that the hidden field of a form has when its value belongs to the visitor who got the page.
static FORM_TOKENS: [&str; 7] = ["_token", "csrf_token", "_csrf_token", "_csrf", "csrfmiddlewaretoken", "authenticity_token", "__RequestVerificationToken"];

/// Why the answer of the app is no page to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Not {
    /// The app could not answer: a copy that is there stays. `public` when what it said instead names nobody.
    Failed { why: String, public: bool },
    /// The app has another answer for this address (a redirect, a 404): a copy that is there goes. `public` when the answer names nobody
    /// and may be given to everyone who asked at this moment.
    Other { status: u16, public: bool },
    /// The page belongs to one visitor.
    Private(Why),
    /// The page may have been cut on its way. Whether it was, [`super::render`] judges by the copy that is there and by what comes next.
    Doubt(Box<Doubt>),
}

/// An answer that may have been cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doubt {
    pub parts: Parts,
    /// Whether the answer said its length, so that only its end looks strange.
    pub has_length: bool,
}

impl Not {
    /// A failure whose answer, if there is any, is given to nobody else.
    #[must_use]
    pub fn failed(why: &str) -> Not {
        Not::Failed { why: why.to_string(), public: false }
    }

    /// The reason, for the report of a deploy and the log.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Not::Failed { why, .. } => why.clone(),
            Not::Other { status: 401 | 403, .. } => "needs a login".to_string(),
            Not::Other { status, .. } => format!("answers {status}"),
            Not::Private(why) => why.to_string(),
            Not::Doubt(_) => Why::NoLength.to_string(),
        }
    }
}

/// The heads of one form of a body.
#[derive(Debug)]
struct Form {
    /// The tag without its quotes.
    tag: String,
    /// The headers after the ones that are written for each request, with the empty line that ends the head.
    head: Box<[u8]>,
    /// The same for a 304.
    unchanged: Box<[u8]>,
    /// Both as blocks of HTTP/2.
    block: Box<[u8]>,
    unchanged_block: Box<[u8]>,
    body: Arc<[u8]>,
}

/// What a file or a page is: only a page has an age.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Page,
    File,
}

/// When and from what a copy was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Made {
    /// Seconds since 1970.
    pub at: u64,
    /// The seconds since 1970 at which its time is up; `u64::MAX` for a page that stays until the next version.
    pub due: u64,
    /// The seconds since 1970 after which it is not given any more.
    pub gone: u64,
    /// The tick of the tables when its render began ([`super::marks`]).
    pub tick: u64,
    pub reads: Reads,
    pub on_write: bool,
    pub says: Says,
}

/// A page or a file, ready to send.
#[derive(Debug)]
pub struct Copy {
    pub class: Class,
    pub kind: Kind,
    pub made: Made,
    /// What the copy was made from, for the disk and for the next render.
    pub parts: Parts,
    /// The digest of the plain body and its type: the same one is the same page.
    pub digest: [u8; 32],
    plain: Form,
    gzip: Option<Form>,
    br: Option<Form>,
    /// The other forms of a picture by their content type, the smallest first ([`Copy::shown`]).
    pub pictures: Vec<(String, Arc<Copy>)>,
    /// The seconds since 1970 of the last request, not newer than eight seconds: all cores write it, so they write it rarely.
    asked: AtomicU64,
    /// Who asks for the address of the page, whichever copy he gets; `None` for a file, and until the page is in the memory.
    pub crowd: Option<Arc<Crowd>>,
    /// Set when somebody said that the page is out of date.
    old: AtomicBool,
}

/// What an answer over HTTPS says with a good certificate ([`crate::http::HSTS_SECONDS`]).
static HSTS: &str = "Strict-Transport-Security: max-age=15552000\r\n";
/// The seconds in which the time of the last request is not written again.
const ASKED_STEP: u64 = 8;

/// The line `Date: ...` of an answer, made once a second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateLine {
    pub now: u64,
    line: String,
    /// The same for HTTP/2.
    block: Vec<u8>,
    /// [`HSTS`] for HTTP/2.
    hsts: Vec<u8>,
}

impl DateLine {
    #[must_use]
    pub fn at(now: u64) -> DateLine {
        let line = format!("Date: {}\r\n", crate::http::http_date(now));
        DateLine { now, block: hpack::block_of(line.as_bytes()), hsts: hpack::block_of(HSTS.as_bytes()), line }
    }

    /// The line for `now`.
    pub fn turn(&mut self, now: u64) {
        if self.now != now {
            *self = DateLine::at(now);
        }
    }
}

/// Writes a number without the machinery of `format!`.
fn digits(out: &mut Vec<u8>, number: u64) {
    let mut text = [0u8; 20];
    let mut at = text.len();
    let mut left = number;
    loop {
        at -= 1;
        text[at] = b'0' + u8::try_from(left % 10).unwrap_or(0);
        left /= 10;
        if left == 0 {
            break;
        }
    }
    out.extend_from_slice(&text[at..]);
}

impl Copy {
    /// Writes the head of the answer to `ask` into `out` and gives the body that follows it; `None` for an answer without one (a 304, a
    /// `HEAD`). `keep` says whether the connection stays open, `hsts` whether it is HTTPS with a certificate that somebody
    /// vouches for ([`crate::certs::vouched_over`]).
    pub fn answer<'c>(&'c self, ask: &Ask<'_>, date: &DateLine, keep: bool, hsts: bool, out: &mut Vec<u8>) -> Option<&'c Arc<[u8]>> {
        let (form, same) = self.form(ask);
        out.extend_from_slice(if same { b"HTTP/1.1 304 Not Modified\r\n" } else { b"HTTP/1.1 200 OK\r\n" });
        out.extend_from_slice(date.line.as_bytes());
        if self.kind == Kind::Page {
            out.extend_from_slice(b"Age: ");
            digits(out, date.now.saturating_sub(self.made.at));
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(if keep { b"Connection: keep-alive\r\n" } else { b"Connection: close\r\n" });
        if hsts {
            out.extend_from_slice(HSTS.as_bytes());
        }
        out.extend_from_slice(if same { &form.unchanged } else { &form.head });
        (!same && !ask.head_only).then_some(&form.body)
    }

    /// The copy that answers a browser with this `Accept`: the first form of the picture that it names, else the picture as it is.
    #[must_use]
    pub fn shown<'c>(self: &'c Arc<Copy>, accept: &str) -> &'c Arc<Copy> {
        self.pictures.iter().find(|(kind, _)| azlin_sdt::text::accepts(accept, kind)).map_or(self, |(_, form)| form)
    }

    /// Whether the form that `ask` takes is here.
    #[must_use]
    pub fn has_form(&self, ask: &Ask<'_>) -> bool {
        !self.parts.no_plain
            || match ask.wants() {
                Wants::Plain => false,
                Wants::Br => self.br.is_some(),
                Wants::Gzip => self.gzip.is_some(),
                Wants::BrOrGzip | Wants::GzipOrBr => self.br.is_some() || self.gzip.is_some(),
            }
    }

    /// [`Copy::answer`] for HTTP/2, which is spoken over HTTPS only: `out` gets the block of the headers.
    pub fn answer_in_blocks<'c>(&'c self, ask: &Ask<'_>, date: &DateLine, hsts: bool, out: &mut Vec<u8>) -> Option<&'c Arc<[u8]>> {
        let (form, same) = self.form(ask);
        hpack::status(out, if same { 304 } else { 200 });
        out.extend_from_slice(&date.block);
        if hsts {
            out.extend_from_slice(&date.hsts);
        }
        if self.kind == Kind::Page {
            let mut age = Vec::with_capacity(20);
            digits(&mut age, date.now.saturating_sub(self.made.at));
            hpack::age(out, &age);
        }
        out.extend_from_slice(if same { &form.unchanged_block } else { &form.block });
        (!same && !ask.head_only).then_some(&form.body)
    }

    /// The form that answers `ask`, and whether the client has it already.
    fn form(&self, ask: &Ask<'_>) -> (&Form, bool) {
        let form = match (ask.wants(), &self.br, &self.gzip) {
            (Wants::Br | Wants::BrOrGzip, Some(br), _) => br,
            (Wants::GzipOrBr, Some(br), None) => br,
            (Wants::Gzip | Wants::GzipOrBr | Wants::BrOrGzip, _, Some(gzip)) => gzip,
            _ => &self.plain,
        };
        (form, !ask.if_none_match.is_empty() && etag_matches(ask.if_none_match, &form.tag))
    }

    /// Whether the client that asks has it already: the answer is a 304.
    #[must_use]
    pub fn is_known(&self, ask: &Ask<'_>) -> bool {
        self.form(ask).1
    }

    /// Notes that somebody asked.
    pub fn touch(&self, now: u64) {
        if now > self.asked.load(Ordering::Relaxed).saturating_add(ASKED_STEP) {
            self.asked.store(now, Ordering::Relaxed);
        }
    }

    /// Notes that a visitor asked: when, and that he is one more.
    pub fn saw(&self, visitor: Option<Visitor>, now: u64) {
        self.touch(now);
        if let (Some(crowd), Some(visitor)) = (&self.crowd, visitor) {
            crowd.saw(visitor, now);
        }
    }

    /// About how many different visitors asked for the page lately.
    #[must_use]
    pub fn visitors(&self, now: u64) -> u32 {
        self.crowd.as_ref().map_or(0, |crowd| crowd.visitors(now))
    }

    /// The seconds since 1970 of the last request, 0 for none.
    #[must_use]
    pub fn asked(&self) -> u64 {
        self.asked.load(Ordering::Relaxed)
    }

    /// The memory that the copy holds.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let forms = [Some(&self.plain), self.gzip.as_ref(), self.br.as_ref()];
        forms.into_iter().flatten().map(|form| form.head.len() + form.unchanged.len() + form.block.len() + form.unchanged_block.len() + form.body.len()).sum::<usize>() + OVERHEAD + self.pictures.iter().map(|(_, form)| form.bytes()).sum::<usize>()
    }

    /// Takes over who asked last from the copy that this one replaces, as a request from before this one was made.
    pub fn follows(&self, before: &Copy) {
        self.asked.store(before.asked().min(self.made.at.saturating_sub(ASKED_STEP + 1)), Ordering::Relaxed);
    }

    /// The page is out of date, whatever its time says.
    pub fn make_old(&self) {
        self.old.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn is_old(&self) -> bool {
        self.old.load(Ordering::Acquire)
    }

    /// Whether somebody asked since the copy was made.
    #[must_use]
    pub fn is_wanted(&self) -> bool {
        self.asked() >= self.made.at
    }
}

/// What the answers of a page differ by, as its `Vary` says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Varies {
    pub phone: bool,
    pub language: bool,
}

/// What goes into a copy: the headers of the app that stay, and the body in its forms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// The tag of a file, which every other way to it gives as well; empty for a page, whose tag is its digest.
    pub tag: String,
    pub content_type: String,
    /// `Cache-Control`, or empty for none.
    pub cache_control: String,
    pub headers: Vec<(String, String)>,
    /// The headers that go with a 304 too (the ones of the site).
    pub added: Vec<(String, String)>,
    pub varies: Varies,
    /// Whether the file is a picture with other forms, or one of these forms.
    pub is_picture: bool,
    /// The body of a file that is not in memory as it is, only packed: whoever takes no packed form gets it elsewhere.
    pub no_plain: bool,
    pub plain: Arc<[u8]>,
    pub gzip: Option<Arc<[u8]>>,
    pub br: Option<Arc<[u8]>>,
    /// The quality of br that the packed forms were made with, 0 before [`Parts::pack`].
    pub quality: u32,
}

fn clean(name: &str, value: &str) -> bool {
    !name.is_empty() && !name.contains([':', ' ']) && !name.chars().chain(value.chars()).any(char::is_control)
}

impl Parts {
    /// See [`Copy::digest`].
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut all = sha256(&self.plain).to_vec();
        all.extend_from_slice(self.content_type.as_bytes());
        sha256(&all)
    }

    /// Takes the bodies of `before` when it is the same page, so that they are neither packed nor held twice. Returns whether it is.
    pub fn same_as(&mut self, before: &Copy) -> bool {
        let same = before.digest == self.digest();
        if same {
            self.plain = Arc::clone(&before.parts.plain);
            (self.br, self.gzip, self.quality) = (before.parts.br.clone(), before.parts.gzip.clone(), before.parts.quality);
        }
        same
    }

    fn form(&self, tag: &str, coding: Option<&str>, body: &Arc<[u8]>) -> Form {
        let tag = coding.map_or_else(|| tag.to_string(), |coding| format!("{tag}-{coding}"));
        let line = |text: &mut String, name: &str, value: &str| {
            if !value.is_empty() && clean(name, value) {
                text.push_str(&format!("{name}: {value}\r\n"));
            }
        };
        let mut shared = String::new();
        line(&mut shared, "ETag", &format!("\"{tag}\""));
        line(&mut shared, "Cache-Control", if self.cache_control.is_empty() { "no-cache" } else { &self.cache_control });
        let vary: Vec<&str> = [(self.is_picture, "Accept"), (self.gzip.is_some() || self.br.is_some(), "Accept-Encoding"), (self.varies.phone, "User-Agent"), (self.varies.language, "Accept-Language")].into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect();
        line(&mut shared, "Vary", &vary.join(", "));
        for (name, value) in &self.added {
            line(&mut shared, name, value);
        }
        let mut head = String::new();
        line(&mut head, "Content-Type", &self.content_type);
        line(&mut head, "Content-Length", &body.len().to_string());
        line(&mut head, "Content-Encoding", coding.unwrap_or(""));
        for (name, value) in &self.headers {
            line(&mut head, name, value);
        }
        let whole = head + &shared;
        let block = |text: &str| hpack::block_of(text.as_bytes()).into_boxed_slice();
        let (block, unchanged_block) = (block(&whole), block(&shared));
        let finished = |text: String| format!("{text}\r\n").into_bytes().into_boxed_slice();
        Form { tag, head: finished(whole), unchanged: finished(shared), block, unchanged_block, body: Arc::clone(body) }
    }

    /// The copy of these parts.
    #[must_use]
    pub fn copy(self, class: Class, kind: Kind, made: Made) -> Copy {
        let digest = self.digest();
        let tag = if self.tag.is_empty() { azlin_sdt::text::base64url(&digest[..16]) } else { self.tag.clone() };
        Copy {
            class,
            kind,
            made,
            digest,
            plain: self.form(&tag, None, &self.plain),
            gzip: self.gzip.as_ref().map(|body| self.form(&tag, Some("gzip"), body)),
            br: self.br.as_ref().map(|body| self.form(&tag, Some("br"), body)),
            pictures: Vec::new(),
            asked: AtomicU64::new(0),
            crowd: None,
            old: AtomicBool::new(false),
            parts: self,
        }
    }

    /// Makes the packed forms, when the body is one that gets smaller. A form that is not smaller is not kept. `quality` is the one of br.
    pub fn pack(&mut self, quality: u32) {
        self.quality = quality;
        if self.plain.len() < SHORTEST_PACKED || !packs(&self.content_type) {
            return;
        }
        let smaller = |made: azlin_sdt::Result<Vec<u8>>| made.ok().filter(|bytes| bytes.len() + bytes.len() / 16 < self.plain.len()).map(Arc::<[u8]>::from);
        self.br = smaller(azlin_sdt::pack::brotli_with(&self.plain, quality));
        self.gzip = smaller(azlin_sdt::pack::gzip_bytes(&self.plain));
    }
}

/// Whether bytes of this type get smaller.
fn packs(content_type: &str) -> bool {
    let kind = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    kind.starts_with("text/") || kind.ends_with("+xml") || kind.ends_with("+json") || matches!(kind.as_str(), "application/json" | "application/xml" | "application/javascript" | "application/wasm" | "application/manifest+json")
}

/// Whether a page holds a form whose hidden value was made for the visitor who asked.
fn has_form_token(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else { return false };
    let named = |name: &str| ["\"", "'"].iter().any(|quote| text.contains(&format!("name={quote}{name}{quote}")));
    FORM_TOKENS.iter().any(|name| named(name)) || named("csrf-token")
}

/// Whether a page of a PHP program ended in an error though its status says 200: the message that PHP writes into the page itself.
fn is_broken(body: &[u8]) -> bool {
    [&b"<b>Fatal error</b>:"[..], b"<b>Parse error</b>:"].iter().any(|message| body.windows(message.len()).any(|window| window == *message))
}

/// Whether `body` is a page that ends before its end, while `before` was a whole one.
#[must_use]
pub fn breaks_off(before: &[u8], body: &[u8]) -> bool {
    let whole = |page: &[u8]| {
        let end = &page[page.len().saturating_sub(4_096)..];
        end.windows(7).any(|window| window.eq_ignore_ascii_case(b"</html>"))
    };
    whole(before) && !whole(body)
}

/// Where the head of an answer ends and its body begins.
#[must_use]
pub fn body_of(answer: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = answer.windows(4).position(|window| window == b"\r\n\r\n")?;
    Some((&answer[..end + 4], &answer[end + 4..]))
}

/// Judges the whole answer of the app, as the relay wrote it. `added` are the headers that the proxy put after the ones of the app, `cookies` the names
/// of the cookies of which the owner of the site says that they change no page: one that the answer sets does not go into the page, and nobody who gets
/// the page gets it.
///
/// # Errors
///
/// Why it is no page to keep.
pub fn read(answer: &[u8], added: &[(String, String)], cookies: &[String]) -> Result<Parts, Not> {
    let broken = || Not::failed("the app sent no whole answer");
    let (head, body) = body_of(answer).ok_or_else(broken)?;
    let head = azrun::http::read_answer(&mut std::io::Cursor::new(head), head.len()).map_err(|_| broken())?;
    let sent = head.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("content-length")).map(|(_, value)| value.parse::<usize>().ok());
    let mut has_length = false;
    for length in sent {
        has_length = true;
        if length != Some(body.len()) {
            return Err(broken());
        }
    }
    let status = head.status;
    let mut parts = Parts { added: added.to_vec(), ..Parts::default() };
    let mut private = None;
    let mut left_out = false;
    let theirs = head.headers.len().saturating_sub(added.len());
    for (name, value) in &head.headers[..theirs] {
        let lower = name.to_ascii_lowercase();
        if lower == "set-cookie" && has_name(cookies.iter().map(String::as_str), cookie_name(value)) {
            left_out = true;
            continue;
        }
        private = of_one_visitor(&lower, value).or(private);
        match lower.as_str() {
            "cache-control" => parts.cache_control = if parts.cache_control.is_empty() { value.clone() } else { format!("{}, {value}", parts.cache_control) },
            "vary" => {
                for what in value.split(',').map(|what| what.trim().to_ascii_lowercase()) {
                    match what.as_str() {
                        // A visitor with a cookie that is not known to be harmless never gets here.
                        "" | "accept-encoding" | "cookie" => {}
                        "user-agent" => parts.varies.phone = true,
                        "accept-language" => parts.varies.language = true,
                        other => private = Some(Why::differs(other)),
                    }
                }
            }
            "content-type" => parts.content_type.clone_from(value),
            // Written new, or true of one connection only.
            "set-cookie" | "pragma" | "connection" | "keep-alive" | "transfer-encoding" | "content-length" | "content-encoding" | "etag" | "last-modified" | "date" | "age" | "expires" | "accept-ranges" | "x-request-id" | "x-runtime" | "server-timing" => {}
            _ => parts.headers.push((name.clone(), value.clone())),
        }
    }
    // What names nobody may be given to all who asked at this moment, when it is the same for all of them. It is given as it came, with every cookie.
    let public = private.is_none() && !left_out && parts.varies == Varies::default();
    if status < 200 || status >= 500 || matches!(status, 408 | 425 | 429) {
        return Err(Not::Failed { why: format!("answered {status}"), public });
    }
    if status != 200 {
        return Err(Not::Other { status, public });
    }
    if let Some(why) = private {
        return Err(Not::Private(why));
    }
    if parts.content_type.to_ascii_lowercase().starts_with("text/html") {
        if body.is_empty() || is_broken(body) {
            return Err(Not::failed("the page is empty or ends in an error of PHP"));
        }
        if has_form_token(body) {
            return Err(Not::Private(Why::FormToken));
        }
    }
    parts.plain = Arc::from(body);
    if !has_length && !ends_well(body) {
        return Err(Not::Doubt(Box::new(Doubt { parts, has_length })));
    }
    Ok(parts)
}

/// Why an answer with this header is for one visitor alone, when it is. `lower` is the name in small letters.
fn of_one_visitor(lower: &str, value: &str) -> Option<Why> {
    match lower {
        "set-cookie" => Some(Why::sets_cookie(value)),
        "content-encoding" if !value.eq_ignore_ascii_case("identity") => Some(Why::PackedByApp),
        "cache-control" | "pragma" => {
            let low = value.to_ascii_lowercase();
            let says = |word: &str| low.split(',').any(|part| part.split('=').next().unwrap_or("").trim() == word);
            [("private", Why::IsPrivate), ("no-store", Why::NoStore), ("no-cache", Why::NoCache)].into_iter().find(|(word, _)| says(word)).map(|(_, why)| why)
        }
        _ => None,
    }
}

impl Parts {
    /// Whether a page that another server judged already is one for everybody by the judgement of this one too.
    #[must_use]
    pub fn is_for_everybody(&self) -> bool {
        let headers = self.headers.iter().map(|(name, value)| (name.to_ascii_lowercase(), value));
        let is_html = self.content_type.to_ascii_lowercase().starts_with("text/html");
        of_one_visitor("cache-control", &self.cache_control).is_none() && headers.clone().all(|(name, value)| of_one_visitor(&name, value).is_none()) && !(is_html && (self.plain.is_empty() || is_broken(&self.plain) || has_form_token(&self.plain)))
    }
}

/// Whether an answer that did not say its length looks whole: the runner ends the connection behind an answer that broke off as behind one
/// that did not. A page ends its HTML, a feed closes its first tag, JSON can be read; of anything else nobody can tell.
fn ends_well(body: &[u8]) -> bool {
    let text = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body).trim_ascii();
    let has = |part: &[u8], word: &[u8]| part.windows(word.len()).any(|window| window.eq_ignore_ascii_case(word));
    match text.first() {
        Some(b'<') if has(&text[..text.len().min(4_096)], b"<html") => has(&text[text.len().saturating_sub(4_096)..], b"</html>"),
        Some(b'<') => closes_its_first_tag(text),
        Some(b'{' | b'[') => serde_json::from_slice::<serde_json::Value>(text).is_ok(),
        _ => false,
    }
}

/// Whether the last tag of a text closes its first one. Comments, and what stands before the first tag, do not count.
fn closes_its_first_tag(text: &[u8]) -> bool {
    let after = |text: &[u8], end: &[u8]| text.windows(end.len()).position(|window| window == end).map(|at| at + end.len());
    let mut start = text;
    loop {
        let end: &[u8] = match start {
            [b'<', b'?', ..] => b"?>",
            [b'<', b'!', b'-', b'-', ..] => b"-->",
            [b'<', b'!', ..] => b">",
            _ => break,
        };
        let Some(at) = after(start, end) else { return false };
        start = start[at..].trim_ascii_start();
    }
    let Some(tag) = start.strip_prefix(b"<") else { return false };
    let name = &tag[..tag.iter().position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/')).unwrap_or(tag.len())];
    let mut last = start;
    while last.ends_with(b"-->") {
        let Some(at) = last.windows(4).rposition(|window| window == b"<!--") else { return false };
        last = last[..at].trim_ascii_end();
    }
    let Some(last) = last.strip_suffix(b">") else { return false };
    let last = last.trim_ascii_end();
    let Some(at) = last.len().checked_sub(name.len() + 2) else { return false };
    !name.is_empty() && last[at..].starts_with(b"</") && last[at + 2..].eq_ignore_ascii_case(name)
}

#[cfg(test)]
#[path = "copy_test.rs"]
mod tests;
