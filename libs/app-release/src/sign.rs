//! The side of the owner: the list of a release folder, and the texts of the two statements. Nothing here touches a secret key. The texts are
//! signed by `azlin_sign` (libs/crypto/examples), with the key from wherever the owner keeps it, and put together in [`crate::bundle`].

use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use crate::{
    files::sha384_of_file,
    list::{is_app, AppRelease, Form, List, ReleaseFile, Rollout, FILE_MAX},
    package,
    refusal::{refuse, Refusal, Why},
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
    pub rollout: Rollout,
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

/// The list of the release folder `folder`: every app with a file for a computer. `before` is the list that is online now; the versions of it
/// that not everyone has yet stay in, so nobody is held back by a newer one.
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
        keep_from(before, plan, &mut releases)?;
    }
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

/// What stays of the list before: the newest version of an app that is not in this release, and for the others the newest one that everyone may
/// have while the new one is not at a hundred percent.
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
            Some(new) if new.rollout.percent(plan.issued) < 100 => {
                let open = before
                    .of(app)
                    .filter(|r| r.version != new.version && r.rollout.percent(plan.issued) >= 100);
                kept.extend(
                    open.max_by(|a, b| version::compare(&a.version, &b.version))
                        .cloned(),
                );
            }
            Some(_) => {}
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

/// The preview: one line for each app and version with its systems and sizes, and what changes against the list before.
#[must_use]
pub fn preview(list: &List, before: Option<&List>) -> String {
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
            steps => format!("{} % now", steps.percent(list.issued)),
        };
        out.push_str(&format!(
            "  {:<20} {:>10} (was {was}) {rollout:<10} {}\n",
            r.app,
            r.version,
            files.join(", ")
        ));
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
