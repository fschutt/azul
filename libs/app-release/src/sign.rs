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
/// # Errors
///
/// A file that is missing or that a client would refuse, an app without a folder, a version that is not above the one before.
pub fn list_of(
    folder: &Path,
    assets: &[Asset],
    plan: &Plan,
    before: Option<&List>,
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
    }
    name_holes(&mut releases, plan, before)?;
    if let Some(before) = before {
        keep_from(before, plan, &mut releases)?;
    }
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
        releases,
    };
    // The reader of the clients decides whether this is a list.
    List::parse(&list.text())
}

/// Gives each release of the plan its `safe-from`: the one that the plan names, or the one of the list before. An app whose hole this release closes gets
/// it for everyone at once, unless the release is halted.
///
/// # Errors
///
/// An app that is not in the release, a version above the release ([`Why::Unreadable`]), or a value below the one before ([`Why::Older`]).
fn name_holes(
    releases: &mut [AppRelease],
    plan: &Plan,
    before: Option<&List>,
) -> Result<(), Refusal> {
    let unknown = |app: &&String| *app != "*" && !releases.iter().any(|r| r.app == **app);
    if let Some(app) = plan.safe_from.keys().find(unknown) {
        return refuse(
            Why::Unreadable,
            format!("the plan names the safe version of {app}, which is not in this release"),
        );
    }
    for release in releases {
        let online = before.and_then(|b| b.newest(&release.app));
        let (was, offered) = online.map_or((&SafeFrom::NoHoleKnown, "none"), |r| {
            (&r.safe_from, r.version.as_str())
        });
        let named = plan
            .safe_from
            .get(&release.app)
            .or_else(|| plan.safe_from.get("*"));
        let safe_from = named.unwrap_or(was).clone();
        if safe_from.forgets(was, offered) {
            return refuse(
                Why::Older,
                format!(
                    "{} {offered} has safe-from {} in the list before, this one says {}: a known hole is never forgotten",
                    release.app,
                    was.text(),
                    safe_from.text()
                ),
            );
        }
        if safe_from.is_above(&release.version) {
            return refuse(
                Why::Unreadable,
                format!(
                    "{} is safe from {} on, and this release is only {}",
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

/// The preview: one line for each app and version with its systems and sizes, and what changes against the list before.
#[must_use]
pub fn preview(list: &List, before: Option<&List>) -> String {
    let mut out = format!(
        "channel {}, made {}, ends {}\n",
        list.channel,
        date(list.issued),
        date(list.until)
    );
    for r in &list.releases {
        // A release that is taken over as it was: whoever signs sees that it is an old one, and which files it has.
        let kept = before.is_some_and(|b| b.releases.contains(r));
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
