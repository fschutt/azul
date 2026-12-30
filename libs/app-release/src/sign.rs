//! The side of the owner: the list of a release folder, and the texts of the two statements. Nothing here touches a secret key. The texts are
//! signed by `azlin_sign` (libs/crypto/examples), with the key from wherever the owner keeps it, and put together in [`crate::bundle`].

use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use crate::{
    files::sha384_of_file,
    list::{is_app, AppRelease, Form, List, ReleaseFile, Rollout, FILE_MAX},
    package,
    refusal::{refuse, Refusal, Why},
    safe_from::SafeFrom,
    version,
};

/// One row of `release-assets.json`, which scripts/demo_publish.py writes beside the files of a release.
#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    /// The package of the app (`AzWriter`).
    pub app: String,
    /// `linux`, `macos-arm64`, `macos-intel`, `windows`, or a phone, which gets its updates from its store.
    pub column: String,
}

/// What the owner says about a release besides its files.
#[derive(Clone, Debug)]
pub struct Plan {
    pub channel: String,
    pub version: String,
    /// The tag of the GitHub release with the files.
    pub tag: String,
    pub issued: u64,
    /// The days until the list ends.
    pub days: u64,
    /// For every app of the release but the ones whose hole it closes: those get it at once.
    pub rollout: Rollout,
    /// The lowest version without a known hole, for each app by its key; the key `*` is for every app of the release. An app that is not named keeps the
    /// value of the list before. The version of the release itself: this release closes a hole. `NotYet`: it has one, and there is no fix.
    pub safe_from: BTreeMap<String, SafeFrom>,
    /// What is new, for each app by its key: the language and the sentence. The key `*` is for every app.
    pub notes: BTreeMap<String, Vec<(String, String)>>,
    /// The folder of an app's files at the first source, by its key (`azwriter` is `docs`).
    pub folders: BTreeMap<String, String>,
}

/// The system of a column of the release page, as a client names it.
#[must_use]
pub fn platform_of(column: &str) -> Option<&'static str> {
    match column {
        "linux" => Some("linux-x86_64"),
        "linux-arm64" => Some("linux-aarch64"),
        "macos-arm64" => Some("macos-aarch64"),
        "macos-intel" => Some("macos-x86_64"),
        "windows" => Some("windows-x86_64"),
        "windows-arm64" => Some("windows-aarch64"),
        _ => None,
    }
}

/// The program of `app` in a package: `<App>.exe`, `<App>-linux`, or the one in the `.app`. The file that is started is the one that carries the
/// name of the app; a package with two such files, or with none, is not signed.
fn program_in(app: &str, files: &[(String, bool)]) -> Result<String, Refusal> {
    let is_it = |path: &str, runs: bool| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let bundle = folder
            .strip_suffix("/Contents/MacOS")
            .is_some_and(|app| app.ends_with(".app") && !app.contains('/'));
        let rest = name.strip_prefix(app);
        if bundle {
            return runs && name == app;
        }
        folder.is_empty()
            && rest.is_some_and(|rest| {
                (runs && (rest.is_empty() || rest.starts_with('-'))) || rest.ends_with(".exe")
            })
    };
    let mut found = files.iter().filter(|(path, runs)| is_it(path, *runs));
    match (found.next(), found.next()) {
        (Some((path, _)), None) => Ok(path.clone()),
        (None, _) => refuse(
            Why::BadPackage,
            format!("the package of {app} has no program {app}"),
        ),
        (Some((a, _)), Some((b, _))) => refuse(
            Why::BadPackage,
            format!("the package of {app} has two programs, {a} and {b}"),
        ),
    }
}

/// The release file of `asset` in `folder`, measured and looked into.
fn file_of(folder: &Path, asset: &Asset, platform: &str) -> Result<ReleaseFile, Refusal> {
    let path = folder.join(&asset.name);
    let (sha384, size) = sha384_of_file(&path)?;
    if !(1..=FILE_MAX).contains(&size) {
        return refuse(Why::BadPackage, format!("{} has {size} bytes", asset.name));
    }
    let program = program_in(&asset.app, &package::look(&path)?)
        .map_err(|e| Refusal::new(e.why, format!("{}: {}", asset.name, e.detail)))?;
    Ok(ReleaseFile {
        platform: platform.to_string(),
        form: Form::Package,
        name: asset.name.clone(),
        size,
        sha384,
        program,
    })
}

/// The list of the release folder `folder`: every app with a file for a computer. `before` is the list that is online now; the version of it that
/// everyone may have stays in, so nobody is held back by a newer one, and there is one to go back to when the newer one is halted.
///
/// A halted release takes its fix along: when nothing else on offer closes the hole, `safe-from` becomes `not-yet` by itself.
///
/// `others` are the lists of all channels that are online ([`newest_lists`]): a hole that one of them names is known in this list too.
///
/// # Errors
///
/// A file that is missing or that a client would refuse, an app without a folder, a version that is not above the one before, a known hole that this
/// list would forget.
pub fn list_of(
    folder: &Path,
    assets: &[Asset],
    plan: &Plan,
    before: Option<&List>,
    others: &[List],
) -> Result<List, Refusal> {
    let bad = |why: String| Refusal::new(Why::Unreadable, why);
    let mut apps: BTreeMap<String, AppRelease> = BTreeMap::new();
    for asset in assets {
        let Some(platform) = platform_of(&asset.column) else {
            continue;
        };
        let key = asset.app.to_ascii_lowercase();
        if !is_app(&key) {
            return Err(bad(format!("{:?} is no name of an app", asset.app)));
        }
        let file = file_of(folder, asset, platform)?;
        if !apps.contains_key(&key) {
            let place = plan.folders.get(&key).ok_or_else(|| {
                bad(format!(
                    "{} has no folder in the list of the downloads",
                    asset.app
                ))
            })?;
            let notes = plan
                .notes
                .get(&key)
                .or_else(|| plan.notes.get("*"))
                .cloned()
                .unwrap_or_default();
            apps.insert(
                key.clone(),
                AppRelease {
                    app: key.clone(),
                    version: plan.version.clone(),
                    folder: place.clone(),
                    tag: plan.tag.clone(),
                    rollout: plan.rollout.clone(),
                    safe_from: SafeFrom::NoHoleKnown,
                    notes,
                    files: Vec::new(),
                },
            );
        }
        if let Some(release) = apps.get_mut(&key) {
            release.files.push(file);
        }
    }
    if apps.is_empty() {
        return Err(bad(format!(
            "{} has no file of an app for a computer",
            folder.display()
        )));
    }
    let mut releases: Vec<AppRelease> = Vec::new();
    for mut release in apps.into_values() {
        release.files.sort_by(|a, b| a.platform.cmp(&b.platform));
        releases.push(release);
    }
    if let Some(before) = before {
        if before.channel != plan.channel || before.issued >= plan.issued {
            return Err(bad(format!("the list before is of the channel {} and of {}: a new one has to be of the same channel and later", before.channel, before.issued)));
        }
        let online = others.iter().find(|l| l.channel == plan.channel);
        if let Some(online) = online.filter(|online| online.issued > before.issued) {
            return refuse(
                Why::Older,
                format!(
                    "the {} list that is online is of {}, and the one that was signed here last is of {}: a later one was signed somewhere else",
                    plan.channel,
                    date(online.issued),
                    date(before.issued)
                ),
            );
        }
    }
    let fresh: Vec<String> = releases.iter().map(|r| r.app.clone()).collect();
    if let Some(before) = before {
        keep_from(before, plan, &mut releases)?;
    }
    name_holes(&mut releases, &fresh, plan, before, others)?;
    reopen_holes(&mut releases);
    releases.sort_by(|a, b| {
        a.app
            .cmp(&b.app)
            .then_with(|| version::compare(&b.version, &a.version))
    });
    let list = List {
        channel: plan.channel.clone(),
        issued: plan.issued,
        until: plan.issued.saturating_add(plan.days.saturating_mul(86_400)),
        // It never goes down: there are documents of that level.
        document_level: before.map_or(1, |before| before.document_level),
        releases,
    };
    // The reader of the clients decides whether this is a list.
    List::parse(&list.text())
}

/// Of several lists the newest one of each channel. Within a channel no hole is forgotten, so the newest list names all that are known there.
#[must_use]
pub fn newest_lists(lists: Vec<List>) -> Vec<List> {
    let mut newest: BTreeMap<String, List> = BTreeMap::new();
    for list in lists {
        let is_older = newest
            .get(&list.channel)
            .is_some_and(|have| have.issued >= list.issued);
        if !is_older {
            newest.insert(list.channel.clone(), list);
        }
    }
    newest.into_values().collect()
}

/// A hole of an app that a list names: the value of its newest version there, and that version.
struct Mark<'a> {
    channel: &'a str,
    safe_from: &'a SafeFrom,
    beside: &'a str,
}

impl Mark<'_> {
    /// Whether a list that offers `version` is behind this mark.
    fn is_ahead_of(&self, version: &str) -> bool {
        self.safe_from.is_ahead_of(self.beside, version)
    }
}

/// The holes of `app` that `lists` name.
fn marks_of<'a>(lists: impl Iterator<Item = &'a List>, app: &str) -> Vec<Mark<'a>> {
    lists
        .filter_map(|list| {
            list.newest(app).map(|r| Mark {
                channel: &list.channel,
                safe_from: &r.safe_from,
                beside: &r.version,
            })
        })
        .filter(|mark| *mark.safe_from != SafeFrom::NoHoleKnown)
        .collect()
}

/// The highest of `marks`: `not-yet`, else the highest version, else `none`.
fn highest(marks: &[&Mark<'_>]) -> SafeFrom {
    let mut high = &SafeFrom::NoHoleKnown;
    for mark in marks {
        let is_higher = match (high, mark.safe_from) {
            (SafeFrom::NotYet, _) | (_, SafeFrom::NoHoleKnown) => false,
            (_, SafeFrom::NotYet) | (SafeFrom::NoHoleKnown, SafeFrom::Version(_)) => true,
            (SafeFrom::Version(have), SafeFrom::Version(new)) => version::newer(new, have),
        };
        if is_higher {
            high = mark.safe_from;
        }
    }
    high.clone()
}

/// Gives the newest version of each app its `safe-from`: the one that the plan names, or the highest one that the list before and the lists of all
/// channels name. An app of the release (`fresh`) whose hole it closes goes to everyone at once, unless the release is halted.
///
/// A mark of another channel can be ahead of everything that this list offers. It cannot be taken over then, and what this channel said before does not
/// answer it: the plan has to name a value, and not `none`. It is asked again at the next signing.
///
/// # Errors
///
/// [`Why::Unreadable`]: an app that is not in the list, or a version above the one on offer. [`Why::Older`]: a known hole would be forgotten.
fn name_holes(
    releases: &mut [AppRelease],
    fresh: &[String],
    plan: &Plan,
    before: Option<&List>,
    others: &[List],
) -> Result<(), Refusal> {
    let unknown = |app: &&String| *app != "*" && !releases.iter().any(|r| r.app == **app);
    if let Some(app) = plan.safe_from.keys().find(unknown) {
        return refuse(
            Why::Unreadable,
            format!("the plan names the safe version of {app}, which is not in this list"),
        );
    }
    let mut newest: BTreeMap<String, String> = BTreeMap::new();
    for r in releases.iter() {
        let have = newest.entry(r.app.clone()).or_default();
        if version::newer(&r.version, have) {
            have.clone_from(&r.version);
        }
    }
    for release in releases
        .iter_mut()
        .filter(|r| newest.get(&r.app) == Some(&r.version))
    {
        let own = marks_of(before.into_iter(), &release.app);
        let theirs = marks_of(others.iter(), &release.app);
        let (ahead, within): (Vec<&Mark<'_>>, Vec<&Mark<'_>>) = theirs
            .iter()
            .partition(|mark| mark.is_ahead_of(&release.version));
        let known: Vec<&Mark<'_>> = own.iter().chain(within).collect();
        let for_all = plan
            .safe_from
            .get("*")
            .filter(|_| fresh.contains(&release.app));
        let named = plan.safe_from.get(&release.app).or(for_all);
        let safe_from = named.cloned().unwrap_or_else(|| highest(&known));
        if let Some(mark) = known
            .iter()
            .find(|mark| safe_from.forgets(mark.safe_from, mark.beside))
        {
            return refuse(
                Why::Older,
                format!(
                    "{} {} has safe-from {} in the {} list, this one says {}: a known hole is never forgotten",
                    release.app,
                    mark.beside,
                    mark.safe_from.text(),
                    mark.channel,
                    safe_from.text()
                ),
            );
        }
        let is_answered = named.is_some() && safe_from != SafeFrom::NoHoleKnown;
        if let Some(mark) = ahead.first().filter(|_| !is_answered) {
            return refuse(
                Why::Older,
                format!(
                    "{} {} has safe-from {} in the {} list, and this list has only {}: name the lowest version without the hole on this channel (--safe-from {}=VERSION), or not-yet",
                    release.app,
                    mark.beside,
                    mark.safe_from.text(),
                    mark.channel,
                    release.version,
                    release.app
                ),
            );
        }
        if safe_from.is_above(&release.version) {
            return refuse(
                Why::Unreadable,
                format!(
                    "{} is safe from {} on, and this list has only {}",
                    release.app,
                    safe_from.text(),
                    release.version
                ),
            );
        }
        release.safe_from = safe_from;
        if closes_hole(release) && !release.rollout.is_halted() {
            release.rollout = Rollout::Everyone;
        }
    }
    Ok(())
}

/// Whether `release` is the first version of its app without the hole.
fn closes_hole(release: &AppRelease) -> bool {
    match &release.safe_from {
        SafeFrom::NoHoleKnown | SafeFrom::NotYet => false,
        SafeFrom::Version(safe) => {
            version::compare(safe, &release.version) == std::cmp::Ordering::Equal
        }
    }
}

/// Says `not-yet` beside each halted release whose hole is closed by nothing that is on offer. 0.3.1 closed the hole of 0.3.0 and is halted: whoever
/// installs the app now gets 0.3.0 with the hole, and `safe-from 0.3.1` would send people to a version that nobody can get.
fn reopen_holes(releases: &mut [AppRelease]) {
    let on_offer: Vec<(String, String)> = releases
        .iter()
        .filter(|r| !r.rollout.is_halted())
        .map(|r| (r.app.clone(), r.version.clone()))
        .collect();
    for release in releases.iter_mut().filter(|r| r.rollout.is_halted()) {
        let is_closed = on_offer
            .iter()
            .any(|(app, version)| *app == release.app && !release.safe_from.has_hole(version));
        if release.safe_from != SafeFrom::NoHoleKnown && !is_closed {
            release.safe_from = SafeFrom::NotYet;
        }
    }
}

/// What stays of the list before: every version of an app that is not in this release. For the others the newest version that everyone may have, or, when
/// there is none, the newest that is not halted; and each halted one above it, so whoever has that one still hears that it was taken back.
fn keep_from(before: &List, plan: &Plan, releases: &mut Vec<AppRelease>) -> Result<(), Refusal> {
    let mut kept: Vec<AppRelease> = Vec::new();
    let mut names: Vec<&str> = before.releases.iter().map(|r| r.app.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    for app in names {
        let Some(newest) = before.newest(app) else {
            continue;
        };
        let new = releases.iter().find(|r| r.app == app);
        match new {
            None => kept.extend(before.of(app).cloned()),
            Some(new)
                if !version::newer(&new.version, &newest.version)
                    && new.version != newest.version =>
            {
                return refuse(Why::Older, format!("{app} is {} in the list before and {} in this release: clients refuse to go back", newest.version, new.version));
            }
            Some(new) => {
                let others = || before.of(app).filter(|r| r.version != new.version);
                let newest_of = |least: u8| {
                    others()
                        .filter(|r| {
                            !r.rollout.is_halted() && r.rollout.percent(plan.issued) >= least
                        })
                        .max_by(|a, b| version::compare(&a.version, &b.version))
                };
                let stays = newest_of(100).or_else(|| newest_of(0));
                let is_told = |r: &&AppRelease| {
                    r.rollout.is_halted()
                        && stays.is_none_or(|stays| version::newer(&r.version, &stays.version))
                };
                kept.extend(others().filter(is_told).chain(stays).cloned());
            }
        }
    }
    releases.extend(kept);
    Ok(())
}

/// The first version of the apps that reads a list with the line `document-level`. (No release with a signed list was out before it.)
pub const READS_DOCUMENT_LEVEL: &str = "0.3.0";

/// `list` names `level` as the highest level of a shared document, and `before` is the list that is online now. A level that is not above the one in the
/// list changes nothing.
///
/// **The rule for the first list with the line.** An app from before [`READS_DOCUMENT_LEVEL`] refuses the whole list, and with it every update after that. So
/// a release that reads the line has to be out before a list has it: each version in the list that is online, and each one in the new list, is that new.
/// Somebody who skipped that release installs once more by hand.
///
/// # Errors
///
/// [`Why::Older`]: there is no list before, or one of the two lists offers a version that cannot read the line.
pub fn name_level(list: &mut List, before: Option<&List>, level: u16) -> Result<(), Refusal> {
    if level <= list.document_level {
        return Ok(());
    }
    let Some(before) = before else {
        return refuse(
            Why::Older,
            format!("the level {level} of documents cannot be in the first list: a release that reads the line has to be out before (--before names its list)"),
        );
    };
    let too_old = |r: &&AppRelease| version::newer(READS_DOCUMENT_LEVEL, &r.version);
    if let Some(old) = before.releases.iter().chain(&list.releases).find(too_old) {
        return refuse(
            Why::Older,
            format!(
                "{} {} is offered and cannot read a list with the level {level} of documents, {READS_DOCUMENT_LEVEL} is the first that can: it would get no update any more",
                old.app, old.version
            ),
        );
    }
    list.document_level = level;
    Ok(())
}

/// The preview: one line for each app and version with its systems and sizes, and what changes against the list before. `others` as in [`list_of`].
#[must_use]
pub fn preview(list: &List, before: Option<&List>, others: &[List]) -> String {
    let mut out = format!(
        "channel {}, made {}, ends {}\n",
        list.channel,
        date(list.issued),
        date(list.until)
    );
    if list.document_level > 1 {
        out.push_str(&format!(
            "shared documents up to the level {}: apps that do not know it ask for an update\n",
            list.document_level
        ));
    }
    for r in &list.releases {
        // A release that is taken over as it was: whoever signs sees that it is an old one, and which files it has.
        // (What it says of holes may be new all the same.)
        let is_same = |old: &AppRelease| {
            *r == AppRelease {
                safe_from: r.safe_from.clone(),
                ..old.clone()
            }
        };
        let kept = before.is_some_and(|b| b.of(&r.app).any(is_same));
        let was = before
            .and_then(|b| b.newest(&r.app))
            .map_or("new", |old| old.version.as_str());
        let files: Vec<String> = r
            .files
            .iter()
            .map(|f| format!("{} {:.1} MB", f.platform, f.size as f64 / 1e6))
            .collect();
        let rollout = match &r.rollout {
            Rollout::Everyone => String::from("everyone"),
            Rollout::Halted => String::from("halted"),
            Rollout::Steps(_) => format!("{} % now", r.rollout.percent(list.issued)),
        };
        out.push_str(&format!(
            "  {:<20} {:>10} (was {was}) {rollout:<10} {}\n",
            r.app,
            r.version,
            files.join(", ")
        ));
        // What the newest version says counts for the app; beside an older one it is history.
        let is_newest = list.newest(&r.app).is_some_and(|n| n.version == r.version);
        let hole = match &r.safe_from {
            _ if !is_newest => None,
            SafeFrom::NoHoleKnown => None,
            SafeFrom::Version(_) if closes_hole(r) => Some(format!(
                "closes a hole: every version below {} is told that it has one",
                r.version
            )),
            SafeFrom::Version(safe) => Some(format!("safe from {safe} on")),
            SafeFrom::NotYet => {
                Some("has a known hole and no fix: every version is told so".to_string())
            }
        };
        if let Some(hole) = hole {
            out.push_str(&format!("  {:<20} {hole}\n", ""));
        }
        if is_newest {
            for line in channel_lines(list, r, before, others) {
                out.push_str(&format!("  {:<20} {line}\n", ""));
            }
        }
        if r.rollout.is_halted() && !kept {
            for line in halted_lines(list, r, before) {
                out.push_str(&format!("  {:<20} {line}\n", ""));
            }
        }
        if kept {
            let hashes: Vec<String> = r
                .files
                .iter()
                .map(|f| format!("{} {}", f.platform, crate::text::hex(&f.sha384[..8])))
                .collect();
            out.push_str(&format!(
                "  {:<20} stays from the list before: {}\n",
                "",
                hashes.join(", ")
            ));
        }
    }
    let gone = before
        .map(|b| {
            b.releases
                .iter()
                .filter(|r| list.newest(&r.app).is_none())
                .map(|r| r.app.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for app in gone {
        out.push_str(&format!("  {app:<20} is no longer in the list\n"));
    }
    out
}

/// What the lists of the other channels say of the holes of `r`, where it differs from this one.
fn channel_lines(
    list: &List,
    r: &AppRelease,
    before: Option<&List>,
    others: &[List],
) -> Vec<String> {
    let was = before.map_or(&SafeFrom::NoHoleKnown, |b| b.safe_from(&r.app));
    let mut lines = Vec::new();
    for other in others.iter().filter(|other| other.channel != list.channel) {
        let Some(theirs) = other.newest(&r.app) else {
            continue;
        };
        let (channel, said) = (&other.channel, theirs.safe_from.text());
        if theirs.safe_from.forgets(&r.safe_from, &r.version) {
            lines.push(format!(
                "the {channel} list says safe-from {said} and does not know this hole: sign it again too"
            ));
        }
        if r.safe_from == theirs.safe_from && r.safe_from != *was {
            lines.push(format!(
                "safe-from {said} comes from the {channel} list: {} has to have that fix too, or say not-yet",
                r.version
            ));
        } else if r.safe_from.forgets(&theirs.safe_from, &theirs.version) {
            lines.push(format!(
                "the {channel} list says safe-from {said} beside {}: is that hole closed here too?",
                theirs.version
            ));
        }
    }
    lines
}

/// What it means that `r` is halted: what people get instead, and that the hole it closed is open again.
fn halted_lines(list: &List, r: &AppRelease, before: Option<&List>) -> Vec<String> {
    let instead = list
        .of(&r.app)
        .filter(|other| !other.rollout.is_halted())
        .max_by(|a, b| version::compare(&a.version, &b.version));
    let mut lines = vec![match instead {
        Some(other) => format!("nobody is offered it, new people get {}", other.version),
        None => {
            "nobody is offered it, and there is no version before it: nobody can install the app"
                .to_string()
        }
    }];
    let was = before.map(|b| b.safe_from(&r.app));
    if let (SafeFrom::NotYet, Some(SafeFrom::Version(was))) = (&r.safe_from, was) {
        lines.push(match instead {
            Some(other) => format!(
                "safe-from goes from {was} to not-yet: the version on offer, {}, has the hole again",
                other.version
            ),
            None => format!("safe-from goes from {was} to not-yet: no version on offer closes the hole"),
        });
    }
    lines
}

/// `2026-12-22` of a time in seconds since 1970 (Howard Hinnant's civil_from_days).
#[must_use]
pub fn date(unix: u64) -> String {
    let z = i64::try_from(unix / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    format!(
        "{:04}-{month:02}-{day:02}",
        yoe + era * 400 + i64::from(month <= 2)
    )
}

#[cfg(test)]
#[path = "sign_test.rs"]
mod tests;
