//! The list of the releases of one channel: every app with its versions, and for each version the files, who gets it when, and what
//! is new.
//!
//! ```text
//! azlin-app-list 1
//! channel stable
//! issued 1781234567
//! until 1815794567
//! app azwriter 0.3.0
//! folder docs
//! tag 0.3.0
//! rollout 10@1781320967 30@1781407367 50@1781493767 100@1781580167
//! safe-from 0.2.4
//! note en Tables keep their column widths.
//! note de Tabellen behalten ihre Spaltenbreiten.
//! file linux-x86_64 package AzWriter-linux.tar.gz 18900000 <SHA-384> AzWriter-linux
//! file macos-aarch64 package AzWriter-macos.tar.gz 19100000 <SHA-384> Azlin Docs.app/Contents/MacOS/AzWriter
//! app azsheets 0.3.0
//! ...
//! ```
//!
//! One text for all apps: one signature, one request, and nobody can put the versions of two days together. An app may stand in it
//! with several versions: while 0.3.1 is on its way to everyone, a computer that does not get it yet still gets 0.3.0. The version before the newest
//! one always stays: when 0.3.1 turns out to be broken it says `rollout halted`, and whoever installs the app then gets 0.3.0 ([`List::recalled`]).
//!
//! `safe-from 0.2.4`: every version of the app below 0.2.4 has a security hole that is known. `safe-from none`: none is known. `safe-from not-yet`:
//! every version has one, and there is no fix. The line is in every release, from the first list on. So an app that was away for some versions still
//! knows that its update closes a hole: with 0.2.3 installed, 0.3.0 is urgent, although the hole was closed in 0.2.4 and 0.3.0 closes none itself.
//!
//! Behind `until` there may be a line `document-level 2`: the highest level of a shared document that a released app knows. A manager can raise a document
//! to a level, and an app that does not know it asks for an update only when this line names the level. Every app knows the level 1, so there is no line for
//! it. An app that was built before there was this line refuses a list with it: `sign::name_level` has the rule for the first one.
//!
//! The last word of a `file` line is the program inside the package, and may hold spaces.

use crate::{
    keys::check_issued,
    package::plain_path,
    refusal::{refuse, Refusal, Why},
    safe_from::SafeFrom,
    text::{self, is_word, Lines},
    version,
};

/// The first word of the text.
pub const KIND: &str = "azlin-app-list";

/// The largest file a list may name.
pub const FILE_MAX: u64 = 2 * 1024 * 1024 * 1024;

const RELEASES_MAX: usize = 400;
const FILES_MAX: usize = 16;
const NOTES_MAX: usize = 40;
const NOTE_LENGTH_MAX: usize = 300;
const STEPS_MAX: usize = 16;

/// What a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A `.tar.gz` that is unpacked ([`crate::package`]).
    Package,
    /// The program itself.
    Program,
}

impl Form {
    const fn word(self) -> &'static str {
        match self {
            Form::Package => "package",
            Form::Program => "program",
        }
    }
}

/// One file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseFile {
    /// `linux-x86_64`, `macos-aarch64` ([`crate::platform`]).
    pub platform: String,
    pub form: Form,
    /// The name at the source.
    pub name: String,
    pub size: u64,
    pub sha384: [u8; 48],
    /// The program, relative to the folder the package is unpacked into. For a bare program the name it gets.
    pub program: String,
}

/// Who gets a release when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rollout {
    /// Everyone at once.
    Everyone,
    /// From a time on for so many percent of the computers. The last step is 100 percent: a list whose steps end below that is refused, because only
    /// the word `halted` takes a version back.
    Steps(Vec<(u8, u64)>),
    /// Nobody: the version was taken back.
    Halted,
}

impl Rollout {
    /// Ten percent after a day, thirty after two, half after three, everyone after four.
    #[must_use]
    pub fn four_days(from: u64) -> Rollout {
        const DAY: u64 = 86_400;
        Rollout::Steps(vec![
            (10, from + DAY),
            (30, from + 2 * DAY),
            (50, from + 3 * DAY),
            (100, from + 4 * DAY),
        ])
    }

    /// How many percent of the computers may have it at `now`.
    #[must_use]
    pub fn percent(&self, now: u64) -> u8 {
        match self {
            Rollout::Everyone => 100,
            Rollout::Halted => 0,
            Rollout::Steps(steps) => steps
                .iter()
                .take_while(|(_, at)| *at <= now)
                .last()
                .map_or(0, |(percent, _)| *percent),
        }
    }

    fn text(&self) -> String {
        match self {
            Rollout::Everyone => String::from("everyone"),
            Rollout::Halted => String::from("halted"),
            Rollout::Steps(steps) => steps
                .iter()
                .map(|(percent, at)| format!("{percent}@{at}"))
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    /// Reads `everyone`, `halted` or the steps.
    ///
    /// # Errors
    ///
    /// What is wrong, as the end of "the list says ...".
    fn parse(value: &str) -> Result<Rollout, &'static str> {
        match value {
            "everyone" => Ok(Rollout::Everyone),
            "halted" => Ok(Rollout::Halted),
            steps => match Rollout::steps(steps) {
                None => Err("a rollout that is none"),
                Some(steps) if steps.last().is_none_or(|(percent, _)| *percent < 100) => {
                    Err("a rollout that ends below 100 percent (only the word halted takes a version back)")
                }
                Some(steps) => Ok(Rollout::Steps(steps)),
            },
        }
    }

    /// `10@1781320967 100@1781407367`: both numbers go up from step to step.
    fn steps(value: &str) -> Option<Vec<(u8, u64)>> {
        let mut steps: Vec<(u8, u64)> = Vec::new();
        for step in value.split(' ') {
            let (percent, at) = step.split_once('@')?;
            let percent = text::number(percent)
                .and_then(|n| u8::try_from(n).ok())
                .filter(|p| (1..=100).contains(p))?;
            let at = text::number(at)?;
            if steps.len() == STEPS_MAX
                || steps.last().is_some_and(|(p, t)| *p >= percent || *t >= at)
            {
                return None;
            }
            steps.push((percent, at));
        }
        Some(steps)
    }

    /// Whether the version was taken back.
    #[must_use]
    pub fn is_halted(&self) -> bool {
        match self {
            Rollout::Halted => true,
            Rollout::Everyone | Rollout::Steps(_) => false,
        }
    }
}

/// Which computers a check asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// A computer in this cohort (0 to 99).
    Cohort(u8),
    /// Somebody else installs the app here (a package manager): it hears of a release when everyone may have it.
    Told,
    /// Every version that is not halted, at once: a tester, a first install.
    All,
}

impl Audience {
    fn may_have(self, rollout: &Rollout, now: u64) -> bool {
        match self {
            Audience::Cohort(cohort) => cohort < rollout.percent(now),
            Audience::Told => rollout.percent(now) >= 100,
            Audience::All => !rollout.is_halted(),
        }
    }
}

/// What a list says about the version that is installed ([`List::recalled`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recall<'a> {
    /// It was not taken back.
    No,
    /// It was, and this older version has no known hole: the person is told and can go back to it.
    GoBack(&'a AppRelease),
    /// It was, and there is no older version that could be recommended: the person is told, and waits for a newer one.
    Wait,
}

/// One version of one app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRelease {
    /// The key of the app (`azwriter`).
    pub app: String,
    pub version: String,
    /// The folder of its files at the first source (`docs`).
    pub folder: String,
    /// The release of its files at the second source (`0.3.0`).
    pub tag: String,
    pub rollout: Rollout,
    /// Never above the version of the release.
    pub safe_from: SafeFrom,
    /// What is new: the language and one sentence, in the order they are shown.
    pub notes: Vec<(String, String)>,
    pub files: Vec<ReleaseFile>,
}

impl AppRelease {
    /// The file for `platform`.
    #[must_use]
    pub fn file_for(&self, platform: &str) -> Option<&ReleaseFile> {
        self.files.iter().find(|f| f.platform == platform)
    }

    /// What is new in `language`, one sentence a line; the English sentences when there are none in it.
    #[must_use]
    pub fn notes_in(&self, language: &str) -> String {
        let of = |language: &str| {
            self.notes
                .iter()
                .filter(|(l, _)| l == language)
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
        };
        let mut lines = of(language);
        if lines.is_empty() {
            lines = of("en");
        }
        lines.join("\n")
    }

    fn write(&self, out: &mut String) {
        out.push_str(&format!(
            "app {} {}\nfolder {}\ntag {}\nrollout {}\nsafe-from {}\n",
            self.app,
            self.version,
            self.folder,
            self.tag,
            self.rollout.text(),
            self.safe_from.text()
        ));
        for (language, note) in &self.notes {
            out.push_str(&format!("note {language} {note}\n"));
        }
        for f in &self.files {
            out.push_str(&format!(
                "file {} {} {} {} {} {}\n",
                f.platform,
                f.form.word(),
                f.name,
                f.size,
                text::hex(&f.sha384),
                f.program
            ));
        }
    }

    /// The lines after `app`, whose value is `head`.
    fn read(head: &str, lines: &mut Lines<'_>) -> Result<AppRelease, Refusal> {
        let bad = |what: &str| {
            Refusal::new(
                Why::Unreadable,
                format!("the list says {what} for {head:?}"),
            )
        };
        let (app, version) = head.split_once(' ').ok_or_else(|| bad("no version"))?;
        if !is_app(app) {
            return Err(bad("no name of an app"));
        }
        if !version::is_version(version) {
            return Err(bad("something that is no version"));
        }
        let folder = lines.take("folder")?;
        let tag = lines.take("tag")?;
        if !is_word(folder, 40) || !is_word(tag, 100) {
            return Err(bad("no plain folder or tag"));
        }
        let rollout = Rollout::parse(lines.take("rollout")?).map_err(bad)?;
        let safe_from = SafeFrom::read(lines.take("safe-from")?, version)
            .map_err(|refusal| bad(&refusal.detail))?;
        let mut notes = Vec::new();
        while let Some(note) = lines.take_if("note") {
            let (language, sentence) = note
                .split_once(' ')
                .ok_or_else(|| bad("a note without a text"))?;
            let is_language = (2..=8).contains(&language.len())
                && language
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'-');
            if !is_language
                || sentence.trim() != sentence
                || sentence.chars().count() > NOTE_LENGTH_MAX
                || notes.len() == NOTES_MAX
            {
                return Err(bad("a note that is none, too long, or one too many"));
            }
            notes.push((language.to_string(), sentence.to_string()));
        }
        let mut files: Vec<ReleaseFile> = Vec::new();
        while let Some(line) = lines.take_if("file") {
            let file = file_from_line(line).ok_or_else(|| bad("a file line that is none"))?;
            if files.len() == FILES_MAX || files.iter().any(|f| f.platform == file.platform) {
                return Err(bad("two files for one system, or too many"));
            }
            files.push(file);
        }
        if files.is_empty() {
            return Err(bad("no file"));
        }
        Ok(AppRelease {
            app: app.to_string(),
            version: version.to_string(),
            folder: folder.to_string(),
            tag: tag.to_string(),
            rollout,
            safe_from,
            notes,
            files,
        })
    }
}

/// Whether `text` is the key of an app: 1 to 40 of `[a-z0-9-]`, starting with a letter.
#[must_use]
pub fn is_app(text: &str) -> bool {
    (1..=40).contains(&text.len())
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<platform> <form> <name> <size> <SHA-384> <program>`.
fn file_from_line(line: &str) -> Option<ReleaseFile> {
    let mut words = line.splitn(6, ' ');
    let platform = words.next()?;
    let (os, arch) = platform.split_once('-')?;
    let part = |p: &str| {
        (1..=16).contains(&p.len())
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if !part(os) || !part(arch) {
        return None;
    }
    let form = match words.next()? {
        "package" => Form::Package,
        "program" => Form::Program,
        _ => return None,
    };
    let name = words.next().filter(|name| is_word(name, 128))?;
    let size = words
        .next()
        .and_then(text::number)
        .filter(|size| (1..=FILE_MAX).contains(size))?;
    let sha384 = words.next().and_then(text::sha384_from_hex)?;
    let program = words.next().filter(|p| plain_path(p).is_some())?;
    if form == Form::Program && program.contains('/') {
        return None;
    }
    Some(ReleaseFile {
        platform: platform.to_string(),
        form,
        name: name.to_string(),
        size,
        sha384,
        program: program.to_string(),
    })
}

/// The list of a channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// `stable` or `beta`.
    pub channel: String,
    /// When it was made and when it ends, in seconds since 1970.
    pub issued: u64,
    pub until: u64,
    /// The highest level of a shared document that a released app knows. 1 and below: the list has no line for it.
    pub document_level: u16,
    pub releases: Vec<AppRelease>,
}

impl List {
    /// The text that the release key signs.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = format!(
            "{KIND} 1\nchannel {}\nissued {}\nuntil {}\n",
            self.channel, self.issued, self.until
        );
        if self.document_level > 1 {
            out.push_str(&format!("document-level {}\n", self.document_level));
        }
        for release in &self.releases {
            release.write(&mut out);
        }
        out
    }

    /// Reads the text. Every line has to be in form, also those of other apps and systems.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`], [`Why::Newer`].
    pub fn parse(text: &str) -> Result<List, Refusal> {
        let mut lines = Lines::open(text, KIND)?;
        let channel = lines.take("channel")?.to_string();
        let mut list = List {
            channel,
            issued: lines.take_number("issued")?,
            until: lines.take_number("until")?,
            document_level: 1,
            releases: Vec::new(),
        };
        if let Some(level) = lines.take_if("document-level") {
            let level = text::number(level).and_then(|level| u16::try_from(level).ok());
            list.document_level = level.ok_or_else(|| {
                Refusal::new(
                    Why::Unreadable,
                    "the list names a level of documents that is none",
                )
            })?;
        }
        if !is_app(&list.channel) || list.until <= list.issued {
            return refuse(
                Why::Unreadable,
                "the list has no channel or ends before it begins",
            );
        }
        while let Some(head) = lines.take_if("app") {
            let release = AppRelease::read(head, &mut lines)?;
            if list.releases.len() == RELEASES_MAX {
                return refuse(Why::Unreadable, "the list has too many releases");
            }
            if list
                .releases
                .iter()
                .any(|r| r.app == release.app && r.version == release.version)
            {
                return refuse(Why::Unreadable, format!("the list has {head:?} twice"));
            }
            // A newer version of an app does not forget a hole that an older one names.
            let forgets = |r: &AppRelease| {
                if version::newer(&r.version, &release.version) {
                    r.safe_from.forgets(&release.safe_from, &release.version)
                } else {
                    release.safe_from.forgets(&r.safe_from, &r.version)
                }
            };
            if list.of(&release.app).any(forgets) {
                return refuse(
                    Why::Unreadable,
                    format!("the list has two versions of {}, and the newer one forgets a hole of the older one", release.app),
                );
            }
            list.releases.push(release);
        }
        lines.end()?;
        // What was read has to be what was signed: a spelling that this reader takes and the writer does not make is a mistake here.
        if list.text() != text {
            return refuse(
                Why::Unreadable,
                "the list is not in the one spelling that is ours",
            );
        }
        Ok(list)
    }

    /// Whether the list counts at `now`: it is for `channel`, not from the future and has not run out.
    ///
    /// # Errors
    ///
    /// [`Why::WrongChannel`], [`Why::Clock`], [`Why::RanOut`].
    pub fn counts(&self, channel: &str, now: u64) -> Result<(), Refusal> {
        if self.channel != channel {
            return refuse(
                Why::WrongChannel,
                format!(
                    "the list is the one of {}, {channel} was asked for",
                    self.channel
                ),
            );
        }
        check_issued("list", self.issued, now)?;
        if now >= self.until {
            return refuse(
                Why::RanOut,
                format!("the list ended at {}, it is {now}", self.until),
            );
        }
        Ok(())
    }

    /// The versions of `app`.
    #[must_use]
    pub fn of(&self, app: &str) -> std::vec::IntoIter<&AppRelease> {
        let versions: Vec<&AppRelease> = self.releases.iter().filter(|r| r.app == app).collect();
        versions.into_iter()
    }

    /// The newest version of `app` in the list, whoever may have it.
    #[must_use]
    pub fn newest(&self, app: &str) -> Option<&AppRelease> {
        self.of(app)
            .max_by(|a, b| version::compare(&a.version, &b.version))
    }

    /// Which versions of `app` have a known hole: what its newest version says, whoever may have that one.
    #[must_use]
    pub fn safe_from(&self, app: &str) -> &SafeFrom {
        self.newest(app)
            .map_or(&SafeFrom::NoHoleKnown, |release| &release.safe_from)
    }

    /// Whether the list has `version` of `app` and says that it is halted.
    #[must_use]
    pub fn is_halted(&self, app: &str, version: &str) -> bool {
        self.of(app)
            .any(|r| r.version == version && r.rollout.is_halted())
    }

    /// What to tell somebody who has `installed` of `app`, when [`List::offer`] has nothing newer: whether that version was taken back, and which older one
    /// for `platform` to go back to. A version with a known hole is not recommended.
    #[must_use]
    pub fn recalled(&self, app: &str, installed: &str, platform: &str) -> Recall<'_> {
        if !self.is_halted(app, installed) {
            return Recall::No;
        }
        let holes = self.safe_from(app);
        self.of(app)
            .filter(|r| {
                r.file_for(platform).is_some()
                    && version::newer(installed, &r.version)
                    && !r.rollout.is_halted()
                    && !holes.has_hole(&r.version)
            })
            .max_by(|a, b| version::compare(&a.version, &b.version))
            .map_or(Recall::Wait, Recall::GoBack)
    }

    /// The newest version of `app` above `installed` that `audience` may have at `now` and that has a file for `platform`. A halted version is offered to
    /// nobody.
    ///
    /// # Errors
    ///
    /// [`Why::NoBuild`] when the list has the app and no version of it runs on this system.
    pub fn offer(
        &self,
        app: &str,
        installed: &str,
        platform: &str,
        audience: Audience,
        now: u64,
    ) -> Result<Option<&AppRelease>, Refusal> {
        if self.of(app).next().is_some() && !self.of(app).any(|r| r.file_for(platform).is_some()) {
            return refuse(
                Why::NoBuild,
                format!("the list has no file of {app} for {platform}"),
            );
        }
        Ok(self
            .of(app)
            .filter(|r| {
                r.file_for(platform).is_some()
                    && version::newer(&r.version, installed)
                    && audience.may_have(&r.rollout, now)
            })
            .max_by(|a, b| version::compare(&a.version, &b.version)))
    }
}

#[cfg(test)]
#[path = "list_test.rs"]
mod tests;
