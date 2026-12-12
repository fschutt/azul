//! Videos in blog posts.
//!
//! A post names a video in one of four ways. Each becomes the same embed: a 16:9 box for a video of
//! `youtube-nocookie.com` or `player.vimeo.com`.
//!
//! - a link on a line of its own: `https://www.youtube.com/watch?v=ID`
//! - the image form: `![title](https://youtu.be/ID)`
//! - the `<iframe>` of the embed dialog of YouTube or Vimeo
//! - a Vimeo link
//!
//! The markdown renderer drops raw HTML, so [`extract`] takes the videos out before it runs and
//! leaves a token line in their place. [`insert`] puts the boxes in after it ran. The box is
//! built here, from an id that was checked. Nothing a post wrote reaches the page as markup.
//! An `<iframe>` from another host stops the build: it is never passed on.
//!
//! A YouTube video makes no request when the page loads. The page holds a dark facade instead: a 16:9 box
//! with the title, a play button (a real `<button>`) and the id of the video in `data-` attributes, and no
//! address of YouTube except the plain link inside `<noscript>` and the link of the printed page. The
//! script `templates/embed.js` makes the frame from the id after the click and puts it in the box. The
//! markup is here, the rules are in `templates/embed.css`. A Vimeo video keeps its frame.

use std::collections::VecDeque;
use crate::docgen::example_block::esc;

/// The longest start time that is taken: 100 hours.
const MAX_START_SECONDS: u32 = 359_999;
/// The most lines an `<iframe>` may span.
const MAX_IFRAME_LINES: usize = 30;

/// The hosts an `<iframe>` of a post may name.
static IFRAME_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "youtube-nocookie.com",
    "www.youtube-nocookie.com",
    "player.vimeo.com",
];
/// The hosts of a link to a YouTube video.
static YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "youtube-nocookie.com",
    "www.youtube-nocookie.com",
];
/// The hosts of a link to a Vimeo video.
static VIMEO_HOSTS: &[&str] = &["vimeo.com", "www.vimeo.com", "player.vimeo.com"];

/// What a frame may do. The frame is the page of another site: it gets no more than it needs.
const FRAME_ALLOW: &str = "encrypted-media; picture-in-picture";
/// What the frame of a facade may do: the same, and play at once, as the click asked for it.
const FACADE_ALLOW: &str = "autoplay; encrypted-media; picture-in-picture";
const FRAME_SANDBOX: &str = "allow-scripts allow-same-origin allow-presentation allow-popups \
                             allow-popups-to-escape-sandbox";

/// A video that was named and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Video {
    /// One YouTube video, in a list when `list` is set.
    YouTube { id: String, list: Option<String>, start: Option<u32> },
    /// A YouTube playlist without a first video.
    YouTubeList { list: String },
    /// One Vimeo video. `hash` is the key of an unlisted video.
    Vimeo { id: String, hash: Option<String>, start: Option<u32> },
}

/// A video and the title of its frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Embed {
    pub video: Video,
    pub title: String,
}

impl Video {
    /// The address of the frame.
    pub fn frame_url(&self) -> String {
        match self {
            Video::YouTube { id, list, start } => {
                let mut query = Vec::new();
                if let Some(s) = start {
                    query.push(format!("start={s}"));
                }
                if let Some(l) = list {
                    query.push(format!("list={l}"));
                }
                let query = if query.is_empty() {
                    String::new()
                } else {
                    format!("?{}", query.join("&"))
                };
                format!("https://www.youtube-nocookie.com/embed/{id}{query}")
            }
            Video::YouTubeList { list } => {
                format!("https://www.youtube-nocookie.com/embed/videoseries?list={list}")
            }
            Video::Vimeo { id, hash, start } => {
                let hash = hash.as_ref().map_or(String::new(), |h| format!("&h={h}"));
                let start = start.map_or(String::new(), |s| format!("#t={s}s"));
                format!("https://player.vimeo.com/video/{id}?dnt=1{hash}{start}")
            }
        }
    }

    /// The page of the video, which the printed page links to.
    pub fn watch_url(&self) -> String {
        match self {
            Video::YouTube { id, list, start } => {
                let list = list.as_ref().map_or(String::new(), |l| format!("&list={l}"));
                let start = start.map_or(String::new(), |s| format!("&t={s}s"));
                format!("https://www.youtube.com/watch?v={id}{list}{start}")
            }
            Video::YouTubeList { list } => format!("https://www.youtube.com/playlist?list={list}"),
            Video::Vimeo { id, hash, .. } => match hash {
                Some(h) => format!("https://vimeo.com/{id}/{h}"),
                None => format!("https://vimeo.com/{id}"),
            },
        }
    }

    fn default_title(&self) -> &'static str {
        match self {
            Video::YouTube { .. } => "YouTube video",
            Video::YouTubeList { .. } => "YouTube playlist",
            Video::Vimeo { .. } => "Vimeo video",
        }
    }
}

// ---- reading a link --------------------------------------------------------------------------

struct Link<'a> {
    host: String,
    segments: Vec<&'a str>,
    query: &'a str,
    fragment: &'a str,
}

/// Splits an `http(s)://` or `//` address. An address with a user, a port or an odd host is refused.
fn split_link(url: &str) -> Option<Link<'_>> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("//"))?;
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let plain_host = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    plain_host.then(|| Link {
        host: host.to_ascii_lowercase(),
        segments: path.split('/').filter(|s| !s.is_empty()).collect(),
        query,
        fragment,
    })
}

/// The value of `key` in a query or a fragment of `a=b&c=d` pairs.
fn param<'a>(pairs: &'a str, key: &str) -> Option<&'a str> {
    pairs
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

fn is_word(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_youtube_id(s: &str) -> bool {
    is_word(s, 11, 11)
}

/// A start time: `90`, `90s`, `1m30s` or `1h2m3s`.
fn parse_time(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().ok().filter(|n| *n <= MAX_START_SECONDS);
    }
    let (mut total, mut number, mut any) = (0u32, String::new(), false);
    for c in s.chars() {
        let unit = match c {
            '0'..='9' => {
                number.push(c);
                continue;
            }
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let n: u32 = number.parse().ok()?;
        number.clear();
        total = total.checked_add(n.checked_mul(unit)?)?;
        any = true;
    }
    (number.is_empty() && any && total <= MAX_START_SECONDS).then_some(total)
}

fn youtube_start(link: &Link) -> Option<u32> {
    param(link.query, "start")
        .or_else(|| param(link.query, "t"))
        .and_then(parse_time)
}

fn youtube_video(link: &Link, id: &str) -> Option<Video> {
    is_youtube_id(id).then(|| Video::YouTube {
        id: id.to_string(),
        list: param(link.query, "list")
            .filter(|l| is_word(l, 10, 64))
            .map(str::to_string),
        start: youtube_start(link),
    })
}

fn youtube(link: &Link) -> Option<Video> {
    let list = || {
        param(link.query, "list")
            .filter(|l| is_word(l, 10, 64))
            .map(|l| Video::YouTubeList { list: l.to_string() })
    };
    match link.segments.as_slice() {
        ["watch"] => match param(link.query, "v") {
            Some(id) => youtube_video(link, id),
            None => list(),
        },
        ["embed", "videoseries"] | ["playlist"] => list(),
        ["embed", id] | ["shorts", id] | ["live", id] | ["v", id] => youtube_video(link, id),
        _ => None,
    }
}

fn vimeo(link: &Link) -> Option<Video> {
    let (id, hash) = match link.segments.as_slice() {
        ["video", id] if link.host == "player.vimeo.com" => (*id, param(link.query, "h")),
        [id] if link.host != "player.vimeo.com" => (*id, None),
        [id, hash] if link.host != "player.vimeo.com" => (*id, Some(*hash)),
        _ => return None,
    };
    let id_ok = (1..=12).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    let hash_ok = hash.is_none_or(|h| {
        (6..=20).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
    });
    (id_ok && hash_ok).then(|| Video::Vimeo {
        id: id.to_string(),
        hash: hash.map(str::to_string),
        start: param(link.fragment, "t").and_then(parse_time),
    })
}

/// The video a link names, or `None` for any other address.
pub fn parse_video_url(url: &str) -> Option<Video> {
    let link = split_link(url.trim())?;
    let host = link.host.as_str();
    if host == "youtu.be" {
        return match link.segments.as_slice() {
            [id] => youtube_video(&link, id),
            _ => None,
        };
    }
    if YOUTUBE_HOSTS.contains(&host) {
        return youtube(&link);
    }
    if VIMEO_HOSTS.contains(&host) {
        return vimeo(&link);
    }
    None
}

/// The video the `src` of an `<iframe>` names. The host must be one of [`IFRAME_HOSTS`].
fn parse_iframe_src(src: &str) -> Result<Video, String> {
    let host = split_link(src.trim()).map(|l| l.host);
    match host {
        Some(h) if IFRAME_HOSTS.contains(&h.as_str()) => parse_video_url(src)
            .ok_or_else(|| format!("the <iframe> source `{src}` is not a video of {h}")),
        _ => Err(format!(
            "the <iframe> source `{src}` is not allowed. A post may embed {}",
            IFRAME_HOSTS.join(", ")
        )),
    }
}

// ---- reading a tag ---------------------------------------------------------------------------

/// The attributes of the opening tag at the start of `html`, and the text after the tag's `>`.
fn open_tag(html: &str) -> Option<(Vec<(String, String)>, &str)> {
    let bytes = html.as_bytes();
    let mut i = html.find(|c: char| c.is_ascii_whitespace() || c == '>')?;
    let mut attributes = Vec::new();
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if *bytes.get(i)? == b'>' {
            return Some((attributes, &html[i + 1..]));
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = html[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let first = *bytes.get(i)?;
            if first == b'"' || first == b'\'' {
                let from = i + 1;
                let len = html[from..].find(first as char)?;
                value = html[from..from + len].to_string();
                i = from + len + 1;
            } else {
                let from = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                value = html[from..i].to_string();
            }
        }
        if name.is_empty() {
            return None;
        }
        attributes.push((name, value));
    }
}

/// The comment that a page holds in the place of something a later pass puts in for a product: `start` is the
/// start of the comment, as `<!-- HERO_PICTURE `, and the comment is `<!-- HERO_PICTURE ci -->`.
pub fn product_marker(start: &str, product: &str) -> String {
    format!("{start}{product} -->")
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn attribute<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// The position of the ASCII `needle` in `haystack`, ignoring case.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// True when the position lies inside a code span of the line.
fn in_code_span(line: &str, at: usize) -> bool {
    line[..at].matches('`').count() % 2 == 1
}

// ---- taking the videos out -------------------------------------------------------------------

/// The line that stands for the video `index`.
pub fn token(index: usize) -> String {
    format!("AZEMBED{index}Z")
}

/// True for a line that [`token`] made.
pub fn is_token_line(line: &str) -> bool {
    let t = line.trim();
    t.strip_prefix("AZEMBED")
        .and_then(|r| r.strip_suffix('Z'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn title_from_alt(alt: &str) -> String {
    let cleaned: String = alt.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '[' | ']')).collect();
    cleaned.trim().chars().take(200).collect()
}

/// The first `![alt](address)` of the line that names a video: where it starts and ends, the alt text
/// and the video.
fn find_image_video(line: &str) -> Option<(usize, usize, String, Video)> {
    let mut from = 0;
    while let Some(rel) = line[from..].find("![") {
        let start = from + rel;
        from = start + 2;
        if in_code_span(line, start) {
            continue;
        }
        let Some(close) = line[start + 2..].find("](") else { continue };
        let alt = &line[start + 2..start + 2 + close];
        let dest_from = start + 2 + close + 2;
        let Some(end_rel) = line[dest_from..].find(')') else { continue };
        let inner = line[dest_from..dest_from + end_rel].trim();
        let address = match inner.strip_prefix('<') {
            Some(r) => r.split('>').next().unwrap_or(""),
            None => inner.split_whitespace().next().unwrap_or(""),
        };
        if let Some(video) = parse_video_url(address) {
            return Some((start, dest_from + end_rel + 1, title_from_alt(alt), video));
        }
    }
    None
}

/// Takes the videos out of a post. Returns the text with a [`token`] line for each video, and the videos
/// in the order of their tokens. Code blocks and code spans are left alone.
///
/// The error says which line of `markdown` is wrong. A post whose `<iframe>` names another host does not
/// build.
pub fn extract(markdown: &str) -> Result<(String, Vec<Embed>), String> {
    let mut queue: VecDeque<(usize, String)> = markdown
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.to_string()))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut embeds: Vec<Embed> = Vec::new();
    let mut fence: Option<char> = None;

    fn put(out: &mut Vec<String>, embeds: &mut Vec<Embed>, embed: Embed) {
        out.push(String::new());
        out.push(token(embeds.len()));
        out.push(String::new());
        embeds.push(embed);
    }

    while let Some((number, line)) = queue.pop_front() {
        let lead = line.trim_start();
        let marker = if lead.starts_with("```") {
            Some('`')
        } else if lead.starts_with("~~~") {
            Some('~')
        } else {
            None
        };
        if let Some(m) = marker {
            fence = match fence {
                None => Some(m),
                Some(open) if open == m => None,
                other => other,
            };
            out.push(line);
            continue;
        }
        if fence.is_some() || line.starts_with("    ") || line.starts_with('\t') {
            out.push(line);
            continue;
        }

        // an <iframe>, which may start in the middle of a line and span several
        if let Some(at) = find_ci(&line, "<iframe").filter(|at| !in_code_span(&line, *at)) {
            let mut block = line[at..].to_string();
            let mut taken = 1;
            while find_ci(&block, "</iframe").is_none() {
                match queue.pop_front() {
                    Some((_, next)) if taken < MAX_IFRAME_LINES => {
                        block.push('\n');
                        block.push_str(&next);
                        taken += 1;
                    }
                    _ => return Err(format!("line {number}: the <iframe> is not closed")),
                }
            }
            let (attributes, after_open) = open_tag(&block)
                .ok_or_else(|| format!("line {number}: the <iframe> tag cannot be read"))?;
            let close = find_ci(after_open, "</iframe")
                .ok_or_else(|| format!("line {number}: the <iframe> is not closed"))?;
            let tail = &after_open[close..];
            let rest = tail.find('>').map_or("", |g| &tail[g + 1..]);
            let src = attribute(&attributes, "src")
                .ok_or_else(|| format!("line {number}: the <iframe> has no src"))?;
            let video = parse_iframe_src(&unescape(src)).map_err(|e| format!("line {number}: {e}"))?;
            let title = attribute(&attributes, "title")
                .map(|t| title_from_alt(&unescape(t)))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| video.default_title().to_string());
            if !line[..at].trim().is_empty() {
                out.push(line[..at].trim_end().to_string());
            }
            put(&mut out, &mut embeds, Embed { video, title });
            if !rest.trim().is_empty() {
                queue.push_front((number, rest.trim_start().to_string()));
            }
            continue;
        }

        // a link on a line of its own
        let alone = line.trim();
        let alone = alone
            .strip_prefix('<')
            .and_then(|r| r.strip_suffix('>'))
            .unwrap_or(alone);
        if alone.starts_with("http") && !alone.contains(char::is_whitespace) {
            if let Some(video) = parse_video_url(alone) {
                let title = video.default_title().to_string();
                put(&mut out, &mut embeds, Embed { video, title });
                continue;
            }
        }

        // the image form, which may stand in the middle of a line
        if let Some((start, end, alt, video)) = find_image_video(&line) {
            let title = if alt.is_empty() { video.default_title().to_string() } else { alt };
            if !line[..start].trim().is_empty() {
                out.push(line[..start].trim_end().to_string());
            }
            put(&mut out, &mut embeds, Embed { video, title });
            if !line[end..].trim().is_empty() {
                queue.push_front((number, line[end..].trim_start().to_string()));
            }
            continue;
        }

        out.push(line);
    }
    Ok((out.join("\n"), embeds))
}

// ---- putting the frames in -------------------------------------------------------------------

/// The address of the script that makes the frame of a facade, from the root of the site.
pub const SCRIPT_PATH: &str = "/embed.js";

/// The play button: a disc and a triangle. It is drawn in the page, so it needs no request.
const PLAY_ICON: &str = "<svg class=\"fl-embed-icon\" viewBox=\"0 0 64 64\" aria-hidden=\"true\" focusable=\"false\">\
    <circle class=\"fl-embed-icon-disc\" cx=\"32\" cy=\"32\" r=\"30\"/>\
    <path class=\"fl-embed-icon-tri\" d=\"M26 20v24l20-12z\"/></svg>";

/// The words under the title: what the click does.
const FACADE_NOTE: &str = "Plays on YouTube. Nothing is loaded before you click.";

/// True when the box of this video is a facade that `embed.js` opens.
fn is_facade(video: &Video) -> bool {
    matches!(video, Video::YouTube { .. } | Video::YouTubeList { .. })
}

/// True when a page that holds these videos needs [`asset_tags`].
pub fn needs_script(embeds: &[Embed]) -> bool {
    embeds.iter().any(|e| is_facade(&e.video))
}

/// The tag of the script that opens the facades, for the head of a page that has one. The script is a file of
/// the site, so a page that limits its scripts to its own site can load it.
pub fn asset_tags() -> String {
    format!("<script src=\"{SCRIPT_PATH}\" defer></script>")
}

/// The attributes the script reads to make the frame: what the video is, and what the frame may do.
fn facade_data(video: &Video, title: &str) -> String {
    let mut out = String::new();
    let mut put = |name: &str, value: &str| out.push_str(&format!(" data-{name}=\"{}\"", esc(value)));
    put("provider", "youtube");
    match video {
        Video::YouTube { id, list, start } => {
            put("id", id);
            if let Some(start) = start {
                put("start", &start.to_string());
            }
            if let Some(list) = list {
                put("list", list);
            }
        }
        Video::YouTubeList { list } => put("list", list),
        Video::Vimeo { .. } => {}
    }
    put("title", title);
    put("allow", FACADE_ALLOW);
    put("sandbox", FRAME_SANDBOX);
    out
}

/// The facade of a YouTube video: a dark 16:9 box with the title and the play button. The frame is not here.
/// A visitor without script gets the link in `<noscript>`.
fn render_facade(embed: &Embed) -> String {
    let title = esc(&embed.title);
    let watch = esc(&embed.video.watch_url());
    format!(
        "<figure class=\"fl-embed fl-embed-facade\" data-pagefind-ignore{data}>\n\
         <div class=\"fl-embed-frame\"><button type=\"button\" class=\"fl-embed-play\">\
         <span class=\"fl-embed-title\">{title}</span>{PLAY_ICON}<span class=\"fl-embed-note\">{FACADE_NOTE}</span></button>\
         <noscript><a class=\"fl-embed-link\" href=\"{watch}\" rel=\"noopener\">{title} on YouTube</a></noscript></div>\n\
         <p class=\"fl-embed-print\"><a href=\"{watch}\">{title}</a></p>\n\
         </figure>",
        data = facade_data(&embed.video, &embed.title),
    )
}

/// The figure for one video: the facade of a YouTube video, or the frame of another one, and a link that only
/// a printed page shows.
pub fn render(embed: &Embed) -> String {
    if is_facade(&embed.video) {
        return render_facade(embed);
    }
    let title = esc(&embed.title);
    format!(
        "<figure class=\"fl-embed\" data-pagefind-ignore>\n\
         <div class=\"fl-embed-frame\"><iframe src=\"{src}\" title=\"{title}\" loading=\"lazy\" allowfullscreen \
         referrerpolicy=\"strict-origin-when-cross-origin\" allow=\"{FRAME_ALLOW}\" sandbox=\"{FRAME_SANDBOX}\"></iframe></div>\n\
         <p class=\"fl-embed-print\"><a href=\"{watch}\">{title}</a></p>\n\
         </figure>",
        src = esc(&embed.video.frame_url()),
        watch = esc(&embed.video.watch_url()),
    )
}

/// Writes `embed.js` into the root of the deployed site.
pub fn write_site_files(root: &std::path::Path) -> anyhow::Result<()> {
    let js = crate::live_templates::get("embed.js", include_str!("../../templates/embed.js"));
    std::fs::write(root.join("embed.js"), js.as_bytes())?;
    Ok(())
}

/// Replaces the tokens of the rendered page with the frames.
pub fn insert(html: &str, embeds: &[Embed]) -> String {
    let mut page = html.to_string();
    for (index, embed) in embeds.iter().enumerate() {
        let token = token(index);
        let paragraph = format!("<p>{token}</p>");
        let figure = render(embed);
        page = if page.contains(&paragraph) {
            page.replace(&paragraph, &figure)
        } else {
            page.replace(&token, &figure)
        };
    }
    page
}

#[cfg(test)]
#[path = "embed_test.rs"]
mod embed_test;
