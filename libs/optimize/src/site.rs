//! The pictures of a site in the forms that are smaller ([`crate::picture`]), and its styles, scripts and SVG pictures without comments
//! and spaces ([`crate::text`]), made once when the site is packed.
//!
//! The forms are kept on this computer by the content of the picture (`smaller/` in the folder of azproxy), so the next deploy makes only those
//! of new pictures. A picture that has no smaller form is kept as that, too.
//!
//! A JPEG gets forms with loss. A PNG gets them only when a page or a style names it and no script does: a script may read its pixels, and
//! then each of them counts. A photo in the package does not say where it was taken.
//!
//! A text stays as it is when somebody looks at its bytes: its name holds a hash, a page names it with its hash (`integrity`) or as a file to
//! open (`<a href>`), a script names it, a source map belongs to it, or it is part of WordPress itself, whose files are compared with a list.

use std::{
    collections::HashSet,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Condvar, Mutex, PoisonError,
    },
    time::{Duration, Instant, SystemTime},
};

use azlin_sdt::{
    compared::Compared,
    error::{Result as SdtResult, SdtError},
    fate::{Failure, Fate, Step, Why},
    hashed::may_hold_hash,
    pack::{processors, side_by_side, step_of, Extra, Keeping, Kept, Optimized, Optimizer, PICTURES},
    pack_room::Taken,
    pack_walk::Walked,
    pattern::Pattern,
    sitemeta::{Hashed, SiteMeta},
    source::read_plain_file,
    text::hex,
};
use azul_crypto::compat::sha256;

use crate::{
    picture::{self, Form, Forms, Left, NotTried, Wish},
    place::{self, Place},
    read::pixels_said,
    text::{self, Text},
};

/// The largest picture that is looked at.
const PICTURE_BYTES: u64 = 40 * 1024 * 1024;
/// The largest text in which names of files are looked for.
const NAMES_BYTES: u64 = 64 * 1024 * 1024;
/// The largest style, script or SVG picture that is made smaller.
const TEXT_BYTES: u64 = 4 * 1024 * 1024;
/// A picture above this is made alone, with all processors: several large ones at once need gigabytes.
const LARGE_BYTES: u64 = 1024 * 1024;
/// The pixels that are worked on at the same moment: a pixel takes 48 bytes at the highest point, so all of them two gigabytes.
const PIXELS_AT_ONCE: usize = 40_000_000;
/// The forms of one package that are held in memory until it is written, and as much again of the photos without their place.
const HELD_BYTES: u64 = 512 * 1024 * 1024;
/// What the kept forms may take on the disk; the ones that were not used the longest go first.
const KEPT_BYTES: u64 = 1024 * 1024 * 1024;
/// What the pictures of one package may take. A site with thousands of photos gets its forms over several packages, and is live after the first.
const MAKE_TIME: Duration = Duration::from_secs(5 * 60);
/// How often it is said how far the pictures are, in seconds.
const TELL_SECS: u64 = 10;
/// The folder of the kept forms.
static KEPT_DIR: &str = "smaller";

/// Makes the forms, and keeps them in a folder.
#[derive(Clone, Debug)]
pub struct Smaller {
    kept: Option<PathBuf>,
    time: Duration,
    tell: Option<Tell>,
}

/// Gets how many pictures are done, and of how many.
pub type Tell = fn(done: usize, all: usize);

/// How far the pictures of a package are.
struct Progress {
    tell: Option<Tell>,
    begun: Instant,
    all: usize,
    done: AtomicUsize,
    /// When it was said last, in seconds after the beginning.
    said: AtomicU64,
}

impl Progress {
    fn one_more(&self) {
        let done = self.done.fetch_add(1, Ordering::Relaxed) + 1;
        let (now, said) = (self.begun.elapsed().as_secs(), self.said.load(Ordering::Relaxed));
        // Of several threads at the same moment one says it.
        if now >= said + TELL_SECS && self.said.compare_exchange(said, now, Ordering::Relaxed, Ordering::Relaxed) == Ok(said) {
            if let Some(tell) = self.tell {
                tell(done, self.all);
            }
        }
    }
}

fn ends(path: &str, ends: &[&str]) -> bool {
    let lower = path.to_ascii_lowercase();
    ends.iter().any(|end| lower.ends_with(end))
}

/// The names of pictures, styles and scripts that stand in the texts of a site: in its pages and styles, and in its scripts.
#[derive(Debug, Default)]
struct Named {
    shown: HashSet<String>,
    scripts: HashSet<String>,
    /// Named in a tag with `integrity`.
    with_hash: HashSet<String>,
    /// Named in a link that opens a file.
    opened: HashSet<String>,
    /// The folders around the scripts that know hashes ([`around`]).
    hashes: HashSet<String>,
    /// What a service worker compares.
    compared: Compared,
    /// A page or a script was too large to look for names in it.
    not_all: bool,
}

static NAMED_ENDS: [&str; 8] = ["jpg", "jpeg", "png", "webp", "css", "js", "mjs", "svg"];

/// The file names in a text: what stands before `.png` and the like, back to a character that no name has.
fn names_in(text: &[u8], into: &mut HashSet<String>) {
    let of_a_name = |byte: u8| !matches!(byte, 0..=b' ' | b'"' | b'\'' | b'(' | b')' | b'/' | b'\\' | b'<' | b'>' | b'=' | b',' | b'`' | b'?' | b'#' | b'{' | b'}' | b';');
    for (at, _) in text.iter().enumerate().filter(|(_, &byte)| byte == b'.') {
        let rest = &text[at + 1..];
        let Some(end) = NAMED_ENDS.iter().find(|end| rest.len() >= end.len() && rest[..end.len()].eq_ignore_ascii_case(end.as_bytes())) else { continue };
        let start = text[..at].iter().rposition(|&byte| !of_a_name(byte)).map_or(0, |before| before + 1);
        if at - start <= 255 {
            into.insert(String::from_utf8_lossy(&text[start..at + 1 + end.len()]).to_ascii_lowercase());
        }
    }
}

/// Whether a text compares the bytes of a file with a hash.
fn says_hash(text: &[u8]) -> bool {
    text.windows(9).any(|part| part.eq_ignore_ascii_case(b"integrity")) && hashes_in(text).next().is_some()
}

/// Where a text writes a hash as `integrity` has it.
fn hashes_in(text: &[u8]) -> impl Iterator<Item = usize> + '_ {
    text.windows(7).enumerate().filter(|(_, part)| [b"sha256-", b"sha384-", b"sha512-"].iter().any(|hash| part.eq_ignore_ascii_case(*hash))).map(|(at, _)| at)
}

/// The shortest hash has so many signs before its `=`.
const HASH_SIGNS: usize = 43;

/// What may be a tag of a page, with its place: from each `<` to the next `>`, empty when that is far away.
fn tags(text: &[u8]) -> impl Iterator<Item = (usize, &[u8])> + '_ {
    let mut end = 0;
    text.iter().enumerate().filter(|(_, &byte)| byte == b'<').map(move |(at, _)| {
        if end <= at {
            end = text[at..].iter().position(|&byte| byte == b'>').map_or(text.len(), |more| at + more);
        }
        (at, if end < text.len() && end - at < 4096 { &text[at..end] } else { &[] })
    })
}

/// Whether a tag has the word `integrity`.
fn has_integrity(tag: &[u8]) -> bool {
    tag.windows(9).any(|part| part.eq_ignore_ascii_case(b"integrity"))
}

/// Whether this is a `<script>` or a `<link>` whose address ends in a whole and plain file name. A script of the page may put a tag together
/// (`'<script src="/js/' + id + '.js"'`), and what follows a "less than" is no tag.
fn names_its_file(tag: &[u8]) -> bool {
    let (kind, mut rest) = tag.split_at(tag.iter().position(u8::is_ascii_whitespace).unwrap_or(tag.len()));
    let wanted = if kind.eq_ignore_ascii_case(b"<script") {
        "src"
    } else if kind.eq_ignore_ascii_case(b"<link") {
        "href"
    } else {
        return false;
    };
    let mut address = None;
    while !rest.trim_ascii_start().is_empty() {
        rest = rest.trim_ascii_start();
        let (name, after) = rest.split_at(rest.iter().position(|&byte| byte == b'=' || byte.is_ascii_whitespace()).unwrap_or(rest.len()));
        let after = after.trim_ascii_start();
        let Some(value) = after.strip_prefix(b"=") else {
            rest = after;
            continue;
        };
        let value = value.trim_ascii_start();
        let quote = value.first().copied().filter(|byte| matches!(byte, b'"' | b'\''));
        let (value, after) = match quote {
            // A quote that does not end: the `>` stands in the value.
            Some(quote) => match value[1..].iter().position(|&byte| byte == quote) {
                Some(end) => (&value[1..=end], &value[end + 2..]),
                None => return false,
            },
            None => value.split_at(value.iter().position(u8::is_ascii_whitespace).unwrap_or(value.len())),
        };
        if address.is_none() && name.eq_ignore_ascii_case(wanted.as_bytes()) {
            address = Some(value);
        }
        rest = after;
    }
    let Some(address) = address.and_then(|address| std::str::from_utf8(address).ok()) else { return false };
    let path = address.split(['?', '#']).next().unwrap_or(address);
    let name = path.rsplit('/').next().unwrap_or(path);
    !name.starts_with('.') && ends(name, &[".css", ".js", ".mjs"]) && name.bytes().all(|sign| sign.is_ascii_alphanumeric() || matches!(sign, b'.' | b'-' | b'_' | b'@'))
}

/// Whether a page writes a hash anywhere but in a tag that names its file. The tag of a style from another host is no reason to keep the own ones.
fn says_hash_apart(text: &[u8]) -> bool {
    if !says_hash(text) {
        return false;
    }
    let mut rest = text.to_vec();
    for (at, tag) in tags(text).filter(|(_, tag)| has_integrity(tag) && names_its_file(tag)) {
        rest[at..at + tag.len()].fill(b' ');
    }
    let left = hashes_in(&rest).next().is_some();
    left
}

/// Whether a text has more hashes than styles and scripts that it names: one of them is of a file whose name stands elsewhere. Only a hash that
/// is written out counts, not the beginning of one that the program makes, and not a word with the same letters.
fn hash_without_name(text: &[u8]) -> bool {
    let mut names = HashSet::new();
    names_in(text, &mut names);
    let written = |at: usize| text.get(at..at + HASH_SIGNS).is_some_and(|signs| signs.iter().all(|sign| sign.is_ascii_alphanumeric() || matches!(sign, b'+' | b'/')));
    hashes_in(text).filter(|&at| written(at + 7)).count() > names.iter().filter(|name| ends(name, &[".css", ".js", ".mjs"])).count()
}

/// What npm writes about its packages: their hashes are of no file of the site.
static OF_PACKAGES: [&str; 3] = ["/package-lock.json", "/.package-lock.json", "/npm-shrinkwrap.json"];

/// The files that a script may load and compare with the hashes it knows. It puts their names together (`"js/" + id + ".js"`), so they cannot be
/// looked for: the ones in its folder count, in the folder above that one, and below both (`/static/js/run.js` loads `/static/css/7.css`). In a
/// plugin or a theme of WordPress all its files count. What such a script names whole is kept wherever it lies.
fn around(path: &str) -> &str {
    let folder = |path: &str| path.trim_end_matches('/').rfind('/').map_or(0, |at| at + 1);
    own_folder(path).unwrap_or(&path[..folder(&path[..folder(path)]).max(1)])
}

/// The folder of the plugin or the theme of WordPress that a file belongs to.
fn own_folder(path: &str) -> Option<&str> {
    ["/wp-content/plugins/", "/wp-content/themes/"].iter().find_map(|all| {
        let name = path.find(all)? + all.len();
        path[name..].find('/').map(|at| &path[..name + at + 1])
    })
}

impl Named {
    fn of(files: &[Walked]) -> SdtResult<Named> {
        let mut named = Named { compared: Compared::of(files)?, ..Named::default() };
        for file in files {
            let script = ends(&file.path, &[".js", ".mjs", ".cjs", ".json", ".wasm"]);
            // A page may hold scripts of its own: what these name stands in the page as well, and is taken as shown. A name that a script
            // puts together is not found; its picture then has no name at all and keeps every pixel.
            if !script && !ends(&file.path, &[".html", ".htm", ".css", ".php", ".xhtml", ".svg"]) {
                continue;
            }
            if file.len > NAMES_BYTES {
                named.not_all = true;
                continue;
            }
            let bytes = read_plain_file(&file.disk, Some(file.len), NAMES_BYTES)?;
            if script {
                names_in(&bytes, &mut named.scripts);
                if says_hash(&bytes) && !ends(&file.path, &OF_PACKAGES) {
                    names_in(&bytes, &mut named.with_hash);
                    named.hashes.insert(around(&file.path).to_string());
                }
                continue;
            }
            names_in(&bytes, &mut named.shown);
            named.tags(&bytes);
            // An import map, a script in the page or a template says a hash apart from the tag of the file: any name of the page may be meant.
            // PHP writes its tags in parts, so there each hash counts.
            let any = if ends(&file.path, &[".php"]) { says_hash(&bytes) } else { says_hash_apart(&bytes) };
            if any {
                names_in(&bytes, &mut named.with_hash);
                // The PHP of a plugin or a theme may know a file by its handle, and another file gives the handle its name.
                if let Some(folder) = own_folder(&file.path).filter(|_| ends(&file.path, &[".php"]) && hash_without_name(&bytes)) {
                    named.hashes.insert(folder.to_string());
                }
            }
            // A page that reads pixels itself.
            if bytes.windows(12).any(|part| part == b"getImageData") {
                names_in(&bytes, &mut named.scripts);
            }
        }
        Ok(named)
    }

    /// The tags of a page that name a file whose bytes count.
    fn tags(&mut self, text: &[u8]) {
        for (_, tag) in tags(text) {
            if has_integrity(tag) {
                names_in(tag, &mut self.with_hash);
            } else if tag.len() > 3 && tag[1].eq_ignore_ascii_case(&b'a') && tag[2].is_ascii_whitespace() {
                names_in(tag, &mut self.opened);
            }
        }
    }

    /// Whether a page shows the picture and no script knows it.
    fn only_shown(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        // An address writes a name with a space or an umlaut in another way: such a picture counts as not named.
        self.shown.contains(&name) && !self.scripts.contains(&name) && !self.not_all
    }

    /// Why the bytes of a style, a script or an SVG picture stay; `None` when nobody looks at them.
    fn stays(&self, path: &str, maps: &HashSet<&str>) -> Option<Why> {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        if ["/wp-admin/", "/wp-includes/"].iter().any(|folder| path.contains(folder)) {
            Some(Why::WordPress)
        } else if self.with_hash.contains(&name) || self.compared.holds(path) || self.hashes.iter().any(|folder| path.starts_with(folder.as_str())) {
            Some(Why::Integrity)
        } else if may_hold_hash(path, &Hashed::Detect) {
            Some(Why::HashedName)
        } else if maps.contains(path) {
            Some(Why::SourceMap)
        } else if self.scripts.contains(&name) {
            Some(Why::ReadByScript)
        } else if self.opened.contains(&name) {
            Some(Why::Opened)
        } else if self.not_all {
            Some(Why::NamesNotRead)
        } else {
            None
        }
    }
}

/// Makes the styles, the scripts and the SVG pictures smaller.
fn texts(files: &[Walked], named: &Named, out: &mut Optimized) -> SdtResult<()> {
    let maps: HashSet<&str> = files.iter().filter_map(|file| file.path.strip_suffix(".map")).collect();
    let mut wanted: Vec<&Walked> = Vec::new();
    for file in files.iter().filter(|file| step_of(&file.path) == Some(Step::Texts)) {
        match named.stays(&file.path, &maps) {
            Some(why) => out.fates.add(Step::Texts, &file.path, Fate::Left(why)),
            None if file.len > TEXT_BYTES => out.fates.add(Step::Texts, &file.path, Fate::Left(Why::TooLarge)),
            None => wanted.push(file),
        }
    }
    let made = side_by_side(&wanted, processors(), |file| -> SdtResult<Text> {
        let bytes = read_plain_file(&file.disk, Some(file.len), TEXT_BYTES)?;
        Ok(match std::str::from_utf8(&bytes) {
            Err(_) => Text::Unclear,
            Ok(source) if ends(&file.path, &[".css"]) => text::css(source),
            Ok(source) if ends(&file.path, &[".svg"]) => text::svg(source),
            Ok(source) => text::js(source),
        })
    });
    for (file, made) in wanted.iter().zip(made) {
        let fate = match made? {
            Text::Smaller(less) => {
                out.changed.push((file.path.clone(), less.into_bytes()));
                Fate::Smaller
            }
            Text::AlreadySmall => Fate::AlreadySmall,
            Text::HasMap => Fate::Left(Why::SourceMap),
            Text::Unclear => Fate::NotUnderstood,
        };
        out.fates.add(Step::Texts, &file.path, fate);
    }
    Ok(())
}

/// What became of a picture whose forms were tried.
fn fate_of(forms: &Forms) -> Fate {
    let both = [&forms.avif, &forms.webp];
    let any = |wanted: fn(&Form) -> bool| both.iter().any(|form| wanted(form));
    if any(|form| matches!(form, Form::Made(_))) {
        Fate::Smaller
    } else if any(|form| matches!(form, Form::Refused)) {
        Fate::Failed(Failure::Encoder)
    } else if any(|form| matches!(form, Form::NotSmaller | Form::LooksDifferent)) {
        Fate::AlreadySmall
    } else {
        // Neither was tried: a photo with colours that AVIF does not carry.
        Fate::Left(Why::Colours)
    }
}

/// What became of a picture that has no forms.
fn fate_of_left(left: Left) -> Fate {
    match left {
        Left::Kind | Left::Broken => Fate::NotUnderstood,
        Left::TooSmall => Fate::Left(Why::TooSmall),
        Left::TooLarge => Fate::Left(Why::TooLarge),
        Left::Moves => Fate::Left(Why::Moves),
        Left::Colours => Fate::Left(Why::Colours),
        Left::Turned => Fate::Left(Why::Turned),
        Left::Stopped => Fate::Failed(Failure::Stopped),
        Left::Memory => Fate::Failed(Failure::Memory),
    }
}

/// What came of one picture.
enum Came {
    Forms(Forms),
    Left(Left),
    /// It has no kept forms, and the time for new ones is up.
    NoTime,
}

impl From<Result<Forms, Left>> for Came {
    fn from(forms: Result<Forms, Left>) -> Came {
        match forms {
            Ok(forms) => Came::Forms(forms),
            Err(left) => Came::Left(left),
        }
    }
}

/// What came of one picture, and what the store said.
struct Looked {
    came: Came,
    unkept: Vec<ErrorKind>,
}

impl Smaller {
    /// `home` is the folder of azproxy on this computer; `None` keeps nothing between two runs.
    #[must_use]
    pub fn new(home: Option<&Path>) -> Smaller {
        Smaller { kept: home.map(|home| home.join(KEPT_DIR)), time: MAKE_TIME, tell: None }
    }

    /// The same with another time for the pictures of a package.
    #[must_use]
    pub fn within(self, time: Duration) -> Smaller {
        Smaller { time, ..self }
    }

    /// The same, and `tell` hears every ten seconds how far the pictures are.
    #[must_use]
    pub fn telling(self, tell: Tell) -> Smaller {
        Smaller { tell: Some(tell), ..self }
    }

    /// The forms of one picture: the kept ones, or new ones as long as `begun` is not longer ago than a package may take.
    fn forms(&self, bytes: Vec<u8>, wish: Wish, at_once: &AtOnce, begun: Instant) -> Looked {
        let name = format!("{}-{}{}", hex(&sha256(&bytes)), picture::MAKER, if wish.loss { "l" } else { "" });
        let mut unkept = Vec::new();
        match self.kept.as_deref().map(|dir| kept(dir, &name)) {
            Some(Ok(Some(forms))) => return Looked { came: forms.into(), unkept },
            Some(Err(error)) => unkept.push(error.kind()),
            Some(Ok(None)) | None => {}
        }
        // A picture whose first bytes do not say how large it is waits until it is alone.
        let pixels = pixels_said(&bytes).unwrap_or(PIXELS_AT_ONCE);
        let forms = at_once.with(pixels, || if begun.elapsed() >= self.time { None } else { Some(picture::forms(bytes, wish)) });
        let Some(forms) = forms else { return Looked { came: Came::NoTime, unkept } };
        // Where there was no memory there may be some next time.
        if let (Some(dir), false) = (&self.kept, forms == Err(Left::Memory)) {
            if let Err(error) = keep(dir, &name, &forms) {
                unkept.push(error.kind());
            }
        }
        Looked { came: forms.into(), unkept }
    }
}

/// The endings of the kept files: one for each form, and the one that says what became of the picture.
static ENDINGS: [&str; 2] = ["avif", "webp"];
static LOOKED_AT: &str = "seen";

/// What became of a form, in one word; one that was made says its digest.
fn word_of(form: &Form) -> String {
    match form {
        Form::Made(bytes) => format!("made:{}", hex(&sha256(bytes))),
        Form::NotSmaller => "not-smaller".to_string(),
        Form::LooksDifferent => "looks-different".to_string(),
        Form::NotTried(NotTried::EachPixelCounts) => "each-pixel-counts".to_string(),
        Form::NotTried(NotTried::HasLoss) => "has-loss".to_string(),
        Form::NotTried(NotTried::Colours) => "colours".to_string(),
        Form::Refused => "refused".to_string(),
    }
}

/// Why a picture has no forms, in one word.
fn word_of_left(left: Left) -> &'static str {
    match left {
        Left::Kind => "left:kind",
        Left::Broken => "left:broken",
        Left::TooSmall => "left:too-small",
        Left::TooLarge => "left:too-large",
        Left::Moves => "left:moves",
        Left::Colours => "left:colours",
        Left::Turned => "left:turned",
        Left::Stopped => "left:stopped",
        Left::Memory => "left:memory",
    }
}

static LEFTS: [Left; 8] = [Left::Kind, Left::Broken, Left::TooSmall, Left::TooLarge, Left::Moves, Left::Colours, Left::Turned, Left::Stopped];

/// The kept forms. `None`: there are none, or not all of them, and they are made again.
///
/// # Errors
///
/// What stands in the way of reading a file that is there.
fn kept(dir: &Path, name: &str) -> io::Result<Option<Result<Forms, Left>>> {
    let there = |ending: &str| match fs::read(dir.join(format!("{name}.{ending}"))) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let Some(text) = there(LOOKED_AT)?.and_then(|text| String::from_utf8(text).ok()) else { return Ok(None) };
    let words: Vec<&str> = text.split_whitespace().collect();
    let found = match words[..] {
        [word] => LEFTS.iter().find(|&&left| word_of_left(left) == word).map(|&left| Err(left)),
        [avif, webp] => {
            let form = |word: &str, ending: &str| -> io::Result<Option<Form>> {
                let Some(digest) = word.strip_prefix("made:") else {
                    // A word that this program does not know is no answer.
                    return Ok([Form::NotSmaller, Form::LooksDifferent, Form::NotTried(NotTried::EachPixelCounts), Form::NotTried(NotTried::HasLoss), Form::NotTried(NotTried::Colours), Form::Refused].into_iter().find(|form| word_of(form) == word));
                };
                Ok(there(ending)?.filter(|bytes| hex(&sha256(bytes)) == digest).map(Form::Made))
            };
            form(avif, ENDINGS[0])?.zip(form(webp, ENDINGS[1])?).map(|(avif, webp)| Ok(Forms { avif, webp }))
        }
        _ => None,
    };
    if found.is_some() {
        used(&dir.join(format!("{name}.{LOOKED_AT}")))?;
    }
    Ok(found)
}

/// Writes down that a kept file was used now: the ones that were not used the longest go first.
fn used(path: &Path) -> io::Result<()> {
    fs::File::options().write(true).open(path)?.set_modified(SystemTime::now())
}

/// Writes a kept file under a name of its own first, so that nobody reads half of it.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let part = dir.join(format!("{name}.{}.{:?}.part", std::process::id(), std::thread::current().id()));
    fs::write(&part, bytes)?;
    fs::rename(&part, dir.join(name))
}

/// Keeps the forms, and last the word that says that they are all there.
fn keep(dir: &Path, name: &str, forms: &Result<Forms, Left>) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let words = match forms {
        Ok(forms) => {
            for (ending, form) in ENDINGS.iter().zip([&forms.avif, &forms.webp]) {
                if let Form::Made(bytes) = form {
                    write(dir, &format!("{name}.{ending}"), bytes)?;
                }
            }
            format!("{} {}\n", word_of(&forms.avif), word_of(&forms.webp))
        }
        Err(left) => format!("{}\n", word_of_left(*left)),
    };
    write(dir, &format!("{name}.{LOOKED_AT}"), words.as_bytes())
}

/// Takes the forms away that were not used the longest, until the rest is at most `most` bytes.
fn trim(dir: &Path, most: u64) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut files: Vec<(String, u64, SystemTime)> = Vec::new();
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        // A name that is no text is none of ours.
        if let Ok(name) = entry.file_name().into_string() {
            files.push((name, meta.len(), meta.modified()?));
        }
    }
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    let mut seen: Vec<(&str, SystemTime)> = files.iter().filter_map(|(name, _, time)| Some((name.strip_suffix(LOOKED_AT).or_else(|| name.strip_suffix(COPY))?, *time))).collect();
    seen.sort_by_key(|&(_, time)| time);
    for (name, _) in seen {
        if total <= most {
            break;
        }
        for (file, size, _) in files.iter().filter(|(file, ..)| file.starts_with(name)) {
            fs::remove_file(dir.join(file))?;
            total = total.saturating_sub(*size);
        }
    }
    Ok(())
}

/// The ending of a kept copy: 32 bytes of digest, then what they are the digest of.
static COPY: &str = "copy";

impl Optimizer for Smaller {
    fn kept(&self, source: &[u8], how: &str) -> Kept {
        let Some(dir) = &self.kept else { return Kept::Nothing };
        let path = dir.join(format!("{}-{how}.{COPY}", hex(&sha256(source))));
        let mut bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Kept::Nothing,
            Err(error) => return Kept::Broken(error.kind()),
        };
        // A copy that is not whole would stop the packager when it reads its file back.
        if bytes.len() < 32 || sha256(&bytes[32..]) != bytes[..32] {
            return Kept::Broken(ErrorKind::InvalidData);
        }
        if let Err(error) = used(&path) {
            return Kept::Broken(error.kind());
        }
        bytes.drain(..32);
        Kept::Found(bytes)
    }

    fn keep(&self, source: &[u8], how: &str, made: &[u8]) -> Keeping {
        let Some(dir) = &self.kept else { return Keeping::NoStore };
        let name = format!("{}-{how}.{COPY}", hex(&sha256(source)));
        match fs::create_dir_all(dir).and_then(|()| write(dir, &name, &[&sha256(made)[..], made].concat())) {
            Ok(()) => Keeping::Done,
            Err(error) => Keeping::Failed(error.kind()),
        }
    }

    fn optimize(&self, meta: &SiteMeta, files: &[Walked]) -> SdtResult<Optimized> {
        let mut out = Optimized::default();
        for file in files {
            let off = match step_of(&file.path) {
                Some(Step::Pictures) => (!meta.optimize.pictures).then_some(Step::Pictures),
                Some(Step::Texts) => (!meta.optimize.texts).then_some(Step::Texts),
                Some(Step::Copies) | None => None,
            };
            if let Some(step) = off {
                out.fates.add(step, &file.path, Fate::Left(Why::TurnedOff));
            }
        }
        if !meta.optimize.pictures && !meta.optimize.texts {
            return Ok(out);
        }
        let named = Named::of(files)?;
        if meta.optimize.texts {
            texts(files, &named, &mut out)?;
        }
        if meta.optimize.pictures {
            self.pictures(meta, files, &named, &mut out)?;
        }
        if let Some(Err(error)) = self.kept.as_deref().map(|dir| trim(dir, KEPT_BYTES)) {
            out.unkept.push(error.kind());
        }
        Ok(out)
    }
}

/// What a picture came to.
struct Photo {
    place: Place,
    /// The ending of each form, and its bytes.
    forms: Vec<(&'static str, Vec<u8>)>,
    fate: Fate,
    unkept: Vec<ErrorKind>,
}

/// Something that several pictures share: takes a part of it when there is as much.
fn takes(left: &AtomicU64, bytes: usize) -> Taken {
    match left.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(bytes as u64)) {
        Ok(_) => Taken::In,
        Err(_) => Taken::NoRoom,
    }
}

/// The pixels that may be worked on at the same moment.
struct AtOnce {
    left: Mutex<usize>,
    back: Condvar,
}

impl AtOnce {
    fn new() -> AtOnce {
        AtOnce { left: Mutex::new(PIXELS_AT_ONCE), back: Condvar::new() }
    }

    /// Does `work` when there is room for `pixels` more; a picture that is larger than all of it waits until it is alone.
    fn with<T>(&self, pixels: usize, work: impl FnOnce() -> T) -> T {
        let need = pixels.min(PIXELS_AT_ONCE);
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        while *left < need {
            left = self.back.wait(left).unwrap_or_else(PoisonError::into_inner);
        }
        *left -= need;
        drop(left);
        let done = work();
        *self.left.lock().unwrap_or_else(PoisonError::into_inner) += need;
        self.back.notify_all();
        done
    }
}

/// The files that get other forms; of any other picture only the place goes.
static WITH_FORMS: [&str; 4] = [".jpg", ".jpeg", ".png", ".webp"];
/// Pictures that say nothing about a place where a reader looks for one.
static WITHOUT_NOTES: [&str; 3] = [".gif", ".bmp", ".ico"];

impl Smaller {
    fn pictures(&self, meta: &SiteMeta, files: &[Walked], named: &Named, out: &mut Optimized) -> SdtResult<()> {
        // A picture that is given to nobody, or only with a preview link, gets no second address in the package.
        let mut closed: Vec<Pattern> = Vec::new();
        for text in meta.routes.deny.iter().chain(&meta.routes.preview_only) {
            closed.push(Pattern::parse(text).map_err(|why| SdtError::input("sdt-toml-value", why))?);
        }
        let mut pictures: Vec<&Walked> = Vec::new();
        // Photos that may still say where they were taken.
        let mut unclear: Vec<&str> = Vec::new();
        for file in files.iter().filter(|file| step_of(&file.path) == Some(Step::Pictures)) {
            if file.len <= PICTURE_BYTES {
                pictures.push(file);
                continue;
            }
            out.fates.add(Step::Pictures, &file.path, Fate::Left(if ends(&file.path, &WITH_FORMS) { Why::TooLarge } else { Why::Kind }));
            if !ends(&file.path, &WITHOUT_NOTES) {
                unclear.push(&file.path);
            }
        }
        let processors = processors();
        let progress = Progress { tell: self.tell, begun: Instant::now(), all: pictures.len(), done: AtomicUsize::new(0), said: AtomicU64::new(0) };
        // What is made is held until the package is written: the forms, and the photos without their place.
        let (forms_left, photos_left, at_once) = (AtomicU64::new(HELD_BYTES), AtomicU64::new(HELD_BYTES), AtOnce::new());
        let make = |file: &&Walked, threads: usize| -> SdtResult<Photo> {
            let bytes = read_plain_file(&file.disk, Some(file.len), PICTURE_BYTES)?;
            let mut place = place::take_out(&bytes);
            let compared = named.compared.holds(&file.path);
            if compared && !matches!(place, Place::NotNamed) {
                place = Place::Unclear(None);
            }
            if let Place::TakenOut(clean) | Place::Unclear(Some(clean)) = &place {
                if takes(&photos_left, clean.len()) == Taken::NoRoom {
                    place = Place::Unclear(None);
                }
            }
            let mut photo = Photo { place, forms: Vec::new(), fate: Fate::Left(Why::Kind), unkept: Vec::new() };
            if closed.iter().any(|pattern| pattern.matches(&meta.routes.address_of(&file.path)).is_some()) {
                photo.fate = Fate::Left(Why::Closed);
            } else if compared {
                photo.fate = Fate::Left(Why::Integrity);
            } else if ends(&file.path, &WITH_FORMS) {
                let looked = self.forms(bytes, Wish { loss: named.only_shown(&file.path), threads }, &at_once, progress.begun);
                photo.unkept = looked.unkept;
                photo.fate = match looked.came {
                    Came::NoTime => Fate::Left(Why::NoTime),
                    Came::Left(left) => fate_of_left(left),
                    Came::Forms(forms) => {
                        let fate = fate_of(&forms);
                        for (ending, form) in ENDINGS.into_iter().zip([forms.avif, forms.webp]) {
                            let Form::Made(bytes) = form else { continue };
                            match takes(&forms_left, bytes.len()) {
                                Taken::In => photo.forms.push((ending, bytes)),
                                Taken::NoRoom => {}
                            }
                        }
                        if fate == Fate::Smaller && photo.forms.is_empty() { Fate::Left(Why::NoRoom) } else { fate }
                    }
                };
            }
            progress.one_more();
            Ok(photo)
        };
        let (large, small): (Vec<&Walked>, Vec<&Walked>) = pictures.into_iter().partition(|file| file.len > LARGE_BYTES);
        // The small ones are what most pages show, and one large one may take as long as a hundred of them.
        let mut made = side_by_side(&small, processors, |file| make(file, 1));
        made.extend(side_by_side(&large, 1, |file| make(file, processors)));
        for (file, photo) in small.into_iter().chain(large).zip(made) {
            let photo = photo?;
            match photo.place {
                Place::NotNamed => {}
                Place::TakenOut(clean) => {
                    out.places += 1;
                    out.changed.push((file.path.clone(), clean));
                }
                Place::Unclear(clean) => {
                    unclear.push(&file.path);
                    if let Some(clean) = clean {
                        out.places += 1;
                        out.changed.push((file.path.clone(), clean));
                    }
                }
            }
            out.files.extend(photo.forms.into_iter().map(|(ending, bytes)| Extra { path: format!("{PICTURES}{ending}{}", file.path), bytes, br: None }));
            out.unkept.extend(photo.unkept);
            out.fates.add(Step::Pictures, &file.path, photo.fate);
        }
        out.files.sort_by(|a, b| a.path.cmp(&b.path));
        if !unclear.is_empty() {
            let shown = unclear.iter().take(5).copied().collect::<Vec<_>>().join(", ");
            let more = if unclear.len() > 5 { format!(" and {} more", unclear.len() - 5) } else { String::new() };
            out.warnings.push(format!("the notes of {shown}{more} may say where the photo was taken: they could not be read, are too large, or a service worker compares the file with a hash"));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "site_test.rs"]
mod tests;
