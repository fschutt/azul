//! The package indexes of one `azci check` call: each index is read once, whatever the number of files and jobs that ask for it, and the
//! parsed form of every index is kept in the folder of the indexes, so that the next call reads a few MiB where the first read 400 MiB.
//!
//! A [`Library`] belongs to one call. It downloads the `Release` files of an image once, reads the package indexes into one [`Index`]
//! and the contents indexes into the files of every package, and answers every later file of the call from memory. The parsed form of an
//! index is a file next to the downloaded index, named by the digest that the `Release` file gives the index: a zstd frame with a
//! checksum around lines of text, a first line that names the form and the digests, and a last line that counts the lines. A form that
//! is cut, damaged or made for other digests is named in a line and made again from the index file.
//!
//! The apt step has a limit of seconds for the whole call ([`LIMIT_VARIABLE`] sets it). Every index that is read says its share and
//! the time it needs, and a read that would end after the limit stops with a line that names the limit.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use crate::{
    apt_index::{self, Files, Image, Index, IndexRef, PackageInfo, Plan},
    private,
};

/// The variable that sets the seconds of the apt step of one call.
pub const LIMIT_VARIABLE: &str = "AZCI_APT_LIMIT";
/// The seconds that the apt step of a call has when the variable is unset.
const DEFAULT_LIMIT: u64 = 900;
const LEAST_LIMIT: u64 = 10;
const MOST_LIMIT: u64 = 86_400;
/// Seconds between two lines that say how far an index is read.
const BEAT_SECONDS: u64 = 15;
/// The first words of the first line of every form.
const FORM_MARK: &str = "azci-apt-form 1";
/// The revision of the rules that make a form from an index: the reading of a `Packages` file, the class of a path in a `Contents` file and
/// the limits `MOST_PACKAGES` and `MOST_PATHS`. A form carries it in its first line, so a form made by other rules is made again.
/// `the_rules_that_make_a_form_have_a_revision_that_goes_with_their_output` holds the lines that the rules give for a sample: when
/// those lines change, the revision goes up by one.
const PARSER_REVISION: u32 = 1;
/// An index file or form that every image leaves out of its list, and a `.part` file, is removed when it is this many seconds old.
const STALE_SECONDS: u64 = 3600;
/// More decoded bytes than this are left unread in a form.
const MOST_FORM_BYTES: u64 = 1 << 29;
const ZSTD_LEVEL: i32 = 3;

/// The limit in seconds that the text of [`LIMIT_VARIABLE`] gives, and a line when the text had to be corrected.
pub fn limit_of(text: Option<&str>) -> (u64, Option<String>) {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return (DEFAULT_LIMIT, None);
    };
    match text.parse::<u64>() {
        Ok(seconds) if (LEAST_LIMIT..=MOST_LIMIT).contains(&seconds) => (seconds, None),
        Ok(seconds) => {
            let used = seconds.clamp(LEAST_LIMIT, MOST_LIMIT);
            (used, Some(format!("{LIMIT_VARIABLE}={seconds} is taken as {used}: the apt step has {LEAST_LIMIT} s at least and {MOST_LIMIT} s at most")))
        }
        Err(_) => (DEFAULT_LIMIT, Some(format!("{LIMIT_VARIABLE}={text:?} is a count of seconds in digits only, {DEFAULT_LIMIT} s is used"))),
    }
}

/// Why a step stopped: the limit of time, or a failure of its own.
#[derive(Debug)]
enum Stop {
    Limit(String),
    Other(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        if why.contains(apt_index::DOWNLOAD_TOO_LONG) {
            Stop::Limit(why)
        } else {
            Stop::Other(why)
        }
    }
}

/// What a library did: the numbers that the tests and the closing line of a call read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub images: usize,
    /// `Release` files downloaded.
    pub releases: usize,
    pub package_forms_read: usize,
    pub package_indexes_parsed: usize,
    pub contents_forms_read: usize,
    pub contents_indexes_parsed: usize,
    /// Parsed forms that were found damaged and made again.
    pub forms_rebuilt: usize,
    pub forms_written: usize,
}

/// One image, read: the packages, the files of every package, and the `Release` digests it was made from.
pub struct Loaded {
    pub index: Index,
    pub files: BTreeMap<String, Files>,
    pub release: String,
}

pub struct Library {
    folder: PathBuf,
    /// The address of a mirror that stands in for the one of the image: a test folder.
    mirror: Option<String>,
    limit: Duration,
    beat: Duration,
    /// The time since the apt step began.
    clock: Rc<dyn Fn() -> Duration>,
    /// Where the lines go.
    say: Rc<dyn Fn(&str)>,
    images: BTreeMap<&'static str, Loaded>,
    /// An image that failed, with the line that says why: the next ask gets the same line and a second try is left out.
    failed: BTreeMap<&'static str, String>,
    /// The limit was passed: every ask after it gets the same line.
    spent: Option<String>,
    pub counts: Counts,
}

fn mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

impl Library {
    pub fn new(folder: PathBuf, limit_seconds: u64, say: Rc<dyn Fn(&str)>) -> Library {
        let start = Instant::now();
        Library::with(folder, None, Duration::from_secs(limit_seconds), Duration::from_secs(BEAT_SECONDS), Rc::new(move || start.elapsed()), say)
    }

    /// A library with every part named: the mirror, the limit, the time between two lines of progress, and the clock.
    pub(crate) fn with(
        folder: PathBuf,
        mirror: Option<String>,
        limit: Duration,
        beat: Duration,
        clock: Rc<dyn Fn() -> Duration>,
        say: Rc<dyn Fn(&str)>,
    ) -> Library {
        Library {
            folder,
            mirror,
            limit,
            beat,
            clock,
            say,
            images: BTreeMap::new(),
            failed: BTreeMap::new(),
            spent: None,
            counts: Counts::default(),
        }
    }

    /// The indexes of the image that `label` (the `runs-on` of a job) names: read at the first ask, shared by every later ask.
    pub fn load(&mut self, label: &str) -> Result<&Loaded, String> {
        let image = apt_index::image_of(label).ok_or_else(|| format!("{label}: no index for this image"))?;
        if self.images.contains_key(image.name) {
            // an image that is loaded answers also after the limit of the call has tripped on another image
            return self.images.get(image.name).ok_or_else(|| format!("{}: the indexes are gone", image.name));
        }
        if let Some(why) = &self.spent {
            return Err(why.clone());
        }
        if let Some(why) = self.failed.get(image.name) {
            return Err(why.clone());
        }
        if !self.images.contains_key(image.name) {
            match self.read_image(image) {
                Ok(loaded) => {
                    self.images.insert(image.name, loaded);
                    self.counts.images += 1;
                }
                Err(Stop::Limit(why)) => {
                    self.spent = Some(why.clone());
                    return Err(why);
                }
                Err(Stop::Other(why)) => {
                    self.failed.insert(image.name, why.clone());
                    return Err(why);
                }
            }
        }
        self.images.get(image.name).ok_or_else(|| format!("{}: the indexes are gone", image.name))
    }

    /// Writes the list of the files that `image` uses (`current-NAME`) and removes the index files and forms that every list leaves out once
    /// they are an hour old, and every `.part` file of that age. A mirror that changes its indexes leaves one set in the folder, and the `.part` file
    /// of a killed call goes after the hour. The hour keeps the files that a call of another process has just fetched and has yet to list.
    fn tidy(&self, image: Image, plan: &Plan) {
        let mut names: Vec<String> = plan.packages.iter().chain(&plan.contents).map(|i| format!("{}.gz", i.digest)).collect();
        names.push(packages_form_name(plan));
        names.extend(plan.contents.iter().map(contents_form_name));
        let list: String = names.iter().map(|n| format!("{n}\n")).collect();
        if crate::fsio::write_whole(&self.folder.join(format!("current-{}", image.name)), &list).is_err() {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.folder) else { return };
        let entries: Vec<fs::DirEntry> = entries.flatten().collect();
        let mut used: BTreeSet<String> = BTreeSet::new();
        for entry in &entries {
            if entry.file_name().to_string_lossy().starts_with("current-") {
                if let Ok(text) = fs::read_to_string(entry.path()) {
                    used.extend(text.lines().map(str::to_string));
                }
            }
        }
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let unlisted = (name.ends_with(".gz") || name.ends_with(".form")) && !used.contains(&name);
            if (unlisted || name.ends_with(".part")) && entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() >= STALE_SECONDS) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// The closing line of a call: what was read, and what was found in the forms.
    pub fn summary(&self) -> String {
        let c = &self.counts;
        format!(
            "{} images, package indexes parsed {} and read from forms {}, contents indexes parsed {} and read from forms {}, forms made again {}, forms written {}, Release files downloaded {}, {:.1} s",
            c.images,
            c.package_indexes_parsed,
            c.package_forms_read,
            c.contents_indexes_parsed,
            c.contents_forms_read,
            c.forms_rebuilt,
            c.forms_written,
            c.releases,
            (self.clock)().as_secs_f64()
        )
    }

    fn say(&self, line: String) {
        (self.say)(&line);
    }

    fn seconds_left(&self) -> u64 {
        self.limit.saturating_sub((self.clock)()).as_secs().max(1)
    }

    /// Stops with the line of the limit when the apt step is over it.
    fn within(&self, what: &str) -> Result<(), Stop> {
        if (self.clock)() >= self.limit {
            return Err(Stop::Limit(over(self.limit, what)));
        }
        Ok(())
    }

    fn read_image(&mut self, image: Image) -> Result<Loaded, Stop> {
        self.within(&format!("the indexes of {}", image.name))?;
        let mirror = self.mirror.clone().unwrap_or_else(|| image.mirror().to_string());
        let say = self.say.clone();
        let name = image.name;
        let began = (self.clock)();
        let plan = apt_index::plan_mirror(&mirror, image, &self.folder, self.seconds_left(), &mut |line| say(&format!("{name}: {line}")))?;
        self.counts.releases += plan.releases;
        self.say(format!("{name}: {} Release files downloaded in {:.1} s", plan.releases, (self.clock)().saturating_sub(began).as_secs_f64()));
        let index = self.packages(image, &plan)?;
        let files = self.contents(image, &plan)?;
        self.tidy(image, &plan);
        let release: Vec<&str> = plan.release.split('+').map(|d| d.get(..12).unwrap_or(d)).collect();
        Ok(Loaded { index, files, release: format!("Release {}", release.join("+")) })
    }

    fn packages(&mut self, image: Image, plan: &Plan) -> Result<Index, Stop> {
        let form = self.folder.join(packages_form_name(plan));
        let digests: Vec<&str> = plan.packages.iter().map(|i| i.digest.as_str()).collect();
        let header = format!("{FORM_MARK} parser {PARSER_REVISION} packages {}", digests.join("+"));
        let began = (self.clock)();
        let mut index = Index::default();
        let result = read_form(&form, &header, &mut |line| add_package_line(&mut index, line));
        match result {
            Ok(Some(bytes)) => {
                self.counts.package_forms_read += 1;
                self.say(format!(
                    "{}: package index: {} packages from the parsed form of {} MiB in {:.1} s",
                    image.name,
                    index.packages.len(),
                    mib(bytes),
                    (self.clock)().saturating_sub(began).as_secs_f64()
                ));
                return Ok(index);
            }
            Ok(None) => {}
            Err(why) => {
                self.counts.forms_rebuilt += 1;
                self.say(format!("{}: the parsed form of the package index is damaged ({why}): it is made again from the index files", image.name));
            }
        }
        let mut index = Index::default();
        let mut gz_bytes = 0;
        for part in &plan.packages {
            self.within(&part.name())?;
            let file = apt_index::fetch_index(part, &self.folder, self.seconds_left(), &mut |line| self.say(line))?;
            gz_bytes += fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            self.read_gz(&file, &part.name(), &mut |reader| index.try_read(reader))?;
        }
        self.counts.package_indexes_parsed += 1;
        self.say(format!(
            "{}: package index: {} packages parsed from {} MiB of gzip in {:.1} s",
            image.name,
            index.packages.len(),
            mib(gz_bytes),
            (self.clock)().saturating_sub(began).as_secs_f64()
        ));
        self.keep(image, "package index", &form, &header, &mut package_lines(&index));
        Ok(index)
    }

    fn contents(&mut self, image: Image, plan: &Plan) -> Result<BTreeMap<String, Files>, Stop> {
        let mut all: BTreeMap<String, Files> = BTreeMap::new();
        for part in &plan.contents {
            // a later file (the updates) replaces what the first file has said
            all.extend(self.contents_of(image, part)?);
        }
        Ok(all)
    }

    fn contents_of(&mut self, image: Image, part: &IndexRef) -> Result<BTreeMap<String, Files>, Stop> {
        let form = self.folder.join(contents_form_name(part));
        let header = format!("{FORM_MARK} parser {PARSER_REVISION} contents {}", part.digest);
        let began = (self.clock)();
        let mut files: BTreeMap<String, Files> = BTreeMap::new();
        let result = read_form(&form, &header, &mut |line| add_contents_line(&mut files, line));
        match result {
            Ok(Some(bytes)) => {
                self.counts.contents_forms_read += 1;
                self.say(format!(
                    "{}: {}: {} packages from the parsed form of {} MiB in {:.1} s",
                    image.name,
                    part.name(),
                    files.len(),
                    mib(bytes),
                    (self.clock)().saturating_sub(began).as_secs_f64()
                ));
                return Ok(files);
            }
            Ok(None) => {}
            Err(why) => {
                self.counts.forms_rebuilt += 1;
                self.say(format!("{}: the parsed form of {} is damaged ({why}): it is made again from the index file", image.name, part.name()));
            }
        }
        self.within(&part.name())?;
        let file = apt_index::fetch_index(part, &self.folder, self.seconds_left(), &mut |line| self.say(line))?;
        let gz_bytes = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        let mut files: BTreeMap<String, Files> = BTreeMap::new();
        self.read_gz(&file, &part.name(), &mut |reader| {
            files = apt_index::read_contents_summary(reader)?;
            Ok(())
        })?;
        self.counts.contents_indexes_parsed += 1;
        self.say(format!(
            "{}: {}: {} packages parsed from {} MiB of gzip in {:.1} s",
            image.name,
            part.name(),
            files.len(),
            mib(gz_bytes),
            (self.clock)().saturating_sub(began).as_secs_f64()
        ));
        self.keep(image, &part.name(), &form, &header, &mut contents_lines(&files));
        Ok(files)
    }

    /// Writes a parsed form: the line that says so, or the line that says the write failed. A call goes on with the form absent.
    fn keep(&mut self, image: Image, what: &str, form: &Path, header: &str, lines: &mut dyn Iterator<Item = String>) {
        match write_form(form, header, lines) {
            Ok(bytes) => {
                self.counts.forms_written += 1;
                self.say(format!("{}: {what}: parsed form of {} MiB kept as {}", image.name, mib(bytes), form.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
            }
            Err(why) => self.say(format!("{}: {what}: writing the parsed form failed ({why}), the next call reads the index file again", image.name)),
        }
    }

    /// An index file through the gzip decoder, in the `parse` of the caller. The clock is looked at with every read of the file: a line of
    /// progress each beat, and a stop with the line of the limit when the read would end after it.
    fn read_gz(&self, file: &Path, what: &str, parse: &mut dyn FnMut(&mut dyn BufRead) -> io::Result<()>) -> Result<(), Stop> {
        let open = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let total = open.metadata().map(|m| m.len()).unwrap_or(0);
        let tripped = Rc::new(RefCell::new(None));
        let now = (self.clock)();
        let watch = Watch {
            file: open,
            total,
            done: 0,
            what: what.to_string(),
            clock: self.clock.clone(),
            say: self.say.clone(),
            limit: self.limit,
            beat: self.beat,
            begun: now,
            last: now,
            tripped: tripped.clone(),
        };
        let mut reader = BufReader::with_capacity(1 << 20, flate2::read::MultiGzDecoder::new(watch));
        let result = parse(&mut reader);
        let message = tripped.borrow_mut().take();
        match (message, result) {
            (Some(message), _) => Err(Stop::Limit(message)),
            (None, Err(e)) => Err(Stop::Other(format!("{what}: {e}"))),
            (None, Ok(())) => Ok(()),
        }
    }
}

/// The name of the form of the package indexes of a plan: the first digits of each digest.
fn packages_form_name(plan: &Plan) -> String {
    let short: Vec<String> = plan.packages.iter().map(IndexRef::short).collect();
    format!("packages-{}.form", short.join("-"))
}

/// The name of the form of one contents index.
fn contents_form_name(part: &IndexRef) -> String {
    format!("contents-{}.form", part.digest)
}

fn over(limit: Duration, what: &str) -> String {
    format!("the apt step is over its limit of {} s at {what}; {LIMIT_VARIABLE}=SECONDS sets the limit", limit.as_secs())
}

/// The file of an index, read through the clock.
struct Watch {
    file: fs::File,
    total: u64,
    done: u64,
    what: String,
    clock: Rc<dyn Fn() -> Duration>,
    say: Rc<dyn Fn(&str)>,
    limit: Duration,
    beat: Duration,
    /// The time when this index began.
    begun: Duration,
    /// The time of the last line of progress.
    last: Duration,
    /// The line of the limit, when it stopped the read: the decoder may give the error another form.
    tripped: Rc<RefCell<Option<String>>>,
}

impl Watch {
    fn trip(&self, message: String) -> io::Error {
        *self.tripped.borrow_mut() = Some(message.clone());
        io::Error::other(message)
    }

    /// The line of progress, and the line of the limit when the rest of the file would end after it.
    fn look(&self, now: Duration) -> Option<String> {
        let spent = now.saturating_sub(self.begun).as_secs_f64();
        let percent = if self.total == 0 { 0 } else { self.done * 100 / self.total };
        let more = if self.done == 0 { 0.0 } else { spent * self.total.saturating_sub(self.done) as f64 / self.done as f64 };
        (self.say)(&format!("reading {}: {percent}% of {} MiB after {spent:.0} s, about {more:.0} s more", self.what, mib(self.total)));
        let ends = now.as_secs_f64() + more;
        if self.done > 0 && ends > self.limit.as_secs_f64() {
            return Some(format!(
                "reading {} would end at about {ends:.0} s of the apt step, past its limit of {} s ({percent}% after {spent:.0} s); {LIMIT_VARIABLE}=SECONDS sets the limit",
                self.what,
                self.limit.as_secs()
            ));
        }
        None
    }
}

impl Read for Watch {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let now = (self.clock)();
        if now >= self.limit {
            return Err(self.trip(over(self.limit, &format!("reading {}", self.what))));
        }
        if now.saturating_sub(self.last) >= self.beat {
            self.last = now;
            if let Some(message) = self.look(now) {
                return Err(self.trip(message));
            }
        }
        let n = self.file.read(buf)?;
        self.done += n as u64;
        Ok(n)
    }
}

// ---------------------------------------------------------------------------------------
// the parsed forms

/// A text where the tab, the line break, the comma and the bar are escaped: the characters that the lines of a form use to part their fields.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ',' => out.push_str("\\c"),
            '|' => out.push_str("\\p"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('c') => out.push(','),
            Some('p') => out.push('|'),
            other => return Err(format!("a backslash is followed by {other:?} in {text:?}")),
        }
    }
    Ok(out)
}

fn groups_text(groups: &[Vec<String>]) -> String {
    groups.iter().map(|group| group.iter().map(|name| escape(name)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join(",")
}

fn groups_of(text: &str) -> Result<Vec<Vec<String>>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(',').map(|group| group.split('|').map(unescape).collect()).collect()
}

fn list_text(names: &[String]) -> String {
    names.iter().map(|name| escape(name)).collect::<Vec<_>>().join(",")
}

fn list_of(text: &str) -> Result<Vec<String>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(',').map(unescape).collect()
}

/// The lines of the form of a package index: one `P` line for each package, one `V` line for each virtual name.
fn package_lines(index: &Index) -> impl Iterator<Item = String> + '_ {
    let packages = index.packages.values().map(|p| {
        format!(
            "P\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            escape(&p.name),
            escape(&p.version),
            escape(&p.source),
            escape(&p.section),
            groups_text(&p.depends),
            groups_text(&p.recommends),
            list_text(&p.provides)
        )
    });
    let provides = index.provides.iter().map(|(name, providers)| format!("V\t{}\t{}", escape(name), list_text(providers)));
    packages.chain(provides)
}

fn add_package_line(index: &mut Index, line: &str) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();
    match fields.as_slice() {
        ["P", name, version, source, section, depends, recommends, provides] => {
            let name = unescape(name)?;
            let info = PackageInfo {
                name: name.clone(),
                version: unescape(version)?,
                source: unescape(source)?,
                section: unescape(section)?,
                depends: groups_of(depends)?,
                recommends: groups_of(recommends)?,
                provides: list_of(provides)?,
            };
            index.packages.insert(name, info);
            Ok(())
        }
        ["V", name, providers] => {
            index.provides.insert(unescape(name)?, list_of(providers)?);
            Ok(())
        }
        _ => Err(format!("an unknown line of {} fields", fields.len())),
    }
}

/// The lines of the form of a contents index: one `C` line for each package, the counts of its files, then the names of its programs.
fn contents_lines(files: &BTreeMap<String, Files>) -> impl Iterator<Item = String> + '_ {
    files.iter().map(|(package, f)| {
        let mut line = format!(
            "C\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            escape(package),
            f.shared,
            f.static_libs,
            f.link_libs,
            f.headers,
            f.data,
            f.docs,
            f.other
        );
        for program in &f.programs {
            line.push('\t');
            line.push_str(&escape(program));
        }
        line
    })
}

fn add_contents_line(files: &mut BTreeMap<String, Files>, line: &str) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [kind, package, counts @ ..] = fields.as_slice() else {
        return Err(format!("a line of {} fields", fields.len()));
    };
    if *kind != "C" || counts.len() < 7 {
        return Err(format!("an unknown line of {} fields", fields.len()));
    }
    let number = |text: &str| text.parse::<usize>().map_err(|_| format!("{text:?} is a word where a count belongs"));
    let programs = counts[7..].iter().map(|p| unescape(p)).collect::<Result<Vec<_>, _>>()?;
    files.insert(
        unescape(package)?,
        Files {
            programs,
            shared: number(counts[0])?,
            static_libs: number(counts[1])?,
            link_libs: number(counts[2])?,
            headers: number(counts[3])?,
            data: number(counts[4])?,
            docs: number(counts[5])?,
            other: number(counts[6])?,
        },
    );
    Ok(())
}

/// A form read line by line into `on_line`: `Ok(None)` when the file is absent, `Ok(Some(size of the file))` when every line and the
/// last line hold, and the reason when the form is cut, damaged or made for other digests than `header` names.
fn read_form(path: &Path, header: &str, on_line: &mut dyn FnMut(&str) -> Result<(), String>) -> Result<Option<u64>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let size = file.metadata().map(|m| m.len()).map_err(|e| format!("{}: {e}", path.display()))?;
    let decoder = zstd::stream::read::Decoder::new(file).map_err(|e| format!("zstd: {e}"))?;
    let reader = BufReader::with_capacity(1 << 20, decoder.take(MOST_FORM_BYTES));
    let (mut failure, mut first, mut body, mut last): (Option<String>, bool, usize, Option<usize>) = (None, true, 0, None);
    apt_index::each_line(reader, |line| {
        if failure.is_some() {
            return;
        }
        if first {
            first = false;
            if line != header {
                failure = Some(format!("the first line is {:?} where {:?} is expected", line.chars().take(80).collect::<String>(), header.chars().take(80).collect::<String>()));
            }
            return;
        }
        if last.is_some() {
            failure = Some("lines follow the last line".to_string());
            return;
        }
        if let Some(count) = line.strip_prefix("end ") {
            last = Some(count.trim().parse().unwrap_or(usize::MAX));
            return;
        }
        body += 1;
        if let Err(why) = on_line(line) {
            failure = Some(format!("line {body}: {why}"));
        }
    })
    .map_err(|e| format!("zstd: {e}"))?;
    if let Some(why) = failure {
        return Err(why);
    }
    if first {
        return Err("the form is empty".to_string());
    }
    match last {
        None => Err("the last line is missing: the form is cut".to_string()),
        Some(count) if count != body => Err(format!("the last line counts {count} lines, the form has {body}")),
        Some(_) => Ok(Some(size)),
    }
}

/// A form made in a file of its own and renamed over `path`, with the mode of a private file: a reader finds the old form or the whole
/// new one. The size of the file.
fn write_form(path: &Path, header: &str, lines: &mut dyn Iterator<Item = String>) -> Result<u64, String> {
    // named by the process and the thread: two threads of one process that write one form write two files
    let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
    let part = path.with_extension(format!("{}.{thread}.part", std::process::id()));
    let failed = |e: io::Error| format!("{}: {e}", path.display());
    let made = (|| -> Result<u64, String> {
        let file = private::create(&part).map_err(failed)?;
        let mut encoder = zstd::stream::write::Encoder::new(file, ZSTD_LEVEL).map_err(failed)?;
        encoder.include_checksum(true).map_err(failed)?;
        let mut out = BufWriter::with_capacity(1 << 20, encoder);
        writeln!(out, "{header}").map_err(failed)?;
        let mut count = 0usize;
        for line in lines {
            out.write_all(line.as_bytes()).map_err(failed)?;
            out.write_all(b"\n").map_err(failed)?;
            count += 1;
        }
        writeln!(out, "end {count}").map_err(failed)?;
        let encoder = out.into_inner().map_err(|e| failed(e.into_error()))?;
        let file = encoder.finish().map_err(failed)?;
        let size = file.metadata().map_err(failed)?.len();
        drop(file);
        fs::rename(&part, path).map_err(failed)?;
        Ok(size)
    })();
    if made.is_err() {
        let _ = fs::remove_file(&part);
    }
    made
}

#[cfg(test)]
#[path = "apt_library_test.rs"]
pub(crate) mod tests;
