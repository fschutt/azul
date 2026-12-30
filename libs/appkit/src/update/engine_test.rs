//! The engine over a server that is a folder: what is offered, fetched and refused.

use azul_app_release::list::Rollout;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    anchors::UpdatePolicy,
    azlin_config::Channel,
    update::{
        released_document_level,
        testkit::{roots, Publish, Web, DAY, LIST, NOW},
        AppPaths,
    },
};

struct Bed {
    _dir: TempDir,
    web: Web,
    paths: AppPaths,
    kept: Mutex<KeptLists>,
    policy: UpdatePolicy,
}

impl Bed {
    fn new(what: &str) -> Bed {
        let dir = TempDir::new(what);
        let web = Web::at(&dir.path().join("web"));
        let home = dir.path().join(".azlin");
        Bed {
            paths: AppPaths::new(&home, &home.join("apps"), "azwriter"),
            _dir: dir,
            web,
            kept: Mutex::default(),
            policy: UpdatePolicy::Signed(roots()),
        }
    }

    fn check_at(&self, installed: &str, channel: Channel, audience: Audience, now: u64) -> Check {
        let url = LIST.replace("{channel}", channel.name());
        let q = CheckRequest {
            app: "azwriter",
            manifest_url: &url,
            policy: &self.policy,
            current_version: installed,
            channel,
            marks: &self.paths.marks(channel),
            cohort: 50,
            audience,
        };
        ListEngine::new(&self.web, &self.kept).check(&q, &roots(), now)
    }

    fn check(&self, installed: &str) -> Check {
        self.check_at(installed, Channel::Stable, Audience::Tester, NOW)
    }

    fn offer(&self, installed: &str) -> Release {
        match self.check(installed) {
            Check::Available(release) => release,
            other => panic!("{other:?}"),
        }
    }

    fn stage(&self, release: &Release) -> Result<Verified, String> {
        ListEngine::new(&self.web, &self.kept).stage(
            "azwriter",
            release,
            &self.paths.staging(),
            &roots(),
            &self.paths.marks(Channel::Stable),
            NOW,
        )
    }

    fn verify(&self, app: &str, path: &Path, release: &Release) -> Result<Verified, String> {
        ListEngine::new(&self.web, &self.kept).verify(
            app,
            path,
            release,
            &roots(),
            &self.paths.marks(Channel::Stable),
            NOW,
        )
    }

    /// The next check asks the server again.
    fn forget(&self) {
        *self.kept.lock().unwrap() = KeptLists::default();
    }
}

fn failed(check: Check) -> String {
    match check {
        Check::Failed(why) => refusal_key(&why).map_or(why, str::to_string),
        other => panic!("{other:?}"),
    }
}

fn key_of(refused: Result<Verified, String>) -> String {
    let why = refused.expect_err("it passed");
    refusal_key(&why).map_or(why, str::to_string)
}

/// A list says that a released app knows the level 2. Each app on this computer hears of it, the one that checked and the one that starts later, and a
/// list without a level takes it back from none of them.
#[test]
fn the_level_of_documents_in_a_list_is_kept_for_every_app() {
    let bed = Bed::new("engine-level");
    let of_notes = AppPaths {
        key: "aznotes".to_string(),
        registry: bed.paths.registry.with_file_name("aznotes"),
        install: bed.paths.install.with_file_name("aznotes"),
    }
    .marks(Channel::Stable);
    let of_writer = bed.paths.marks(Channel::Stable);
    bed.web.publish(&Publish::stable("1.0.0"), &["AzWriter"]);
    bed.offer("0");
    assert_eq!(released_document_level(&of_writer), 0);

    bed.forget();
    let raised = Publish {
        issued: NOW - DAY + 1,
        document_level: 2,
        ..Publish::stable("1.0.1")
    };
    bed.web.publish(&raised, &["AzWriter"]);
    // The app that runs is the newest one already: there is no update to offer, and the level counts all the same.
    assert_eq!(bed.check("1.0.1"), Check::UpToDate);
    assert_eq!(released_document_level(&of_writer), 2);
    assert_eq!(released_document_level(&of_notes), 2);

    bed.forget();
    let next = Publish {
        issued: NOW - DAY + 2,
        ..Publish::stable("1.0.2")
    };
    bed.web.publish(&next, &["AzWriter"]);
    bed.offer("1.0.1");
    assert_eq!(released_document_level(&of_writer), 2);

    // marks that cannot be read name no level: nobody is told to update because of a damaged file
    std::fs::write(of_writer.list_file(), b"{").unwrap();
    assert_eq!(released_document_level(&of_writer), 0);
}

#[test]
fn a_release_is_offered_fetched_and_checked_again() {
    let bed = Bed::new("engine");
    bed.web
        .publish(&Publish::stable("1.0.0"), &["AzWriter", "AzMail"]);
    let release = bed.offer("0");
    assert_eq!(
        (release.version.as_str(), release.channel.as_str()),
        ("1.0.0", "stable")
    );
    assert_eq!(
        release.download_url,
        "https://mirror.example/AzWriter-1.0.0.tar.gz"
    );
    assert_eq!(release.notes_in("de"), ["This is 1.0.0."]);
    assert!(release.digest.starts_with("sha384:"));
    let verified = bed.stage(&release).unwrap();
    assert_eq!(verified.file().unwrap().program, "AzWriter-program");
    // through a file and back, as staged.json keeps it
    let kept: Release = serde_json::from_str(&serde_json::to_string(&release).unwrap()).unwrap();
    assert_eq!(kept, release);
    assert_eq!(bed.verify("azwriter", verified.path(), &kept), Ok(verified));
    assert_eq!(bed.check("1.0.0"), Check::UpToDate);
    assert_eq!(
        bed.web.count("stable.json"),
        1,
        "one list for a minute of questions"
    );
}

#[test]
fn the_cohort_waits_for_its_turn_and_hears_of_an_app_that_is_missing_here() {
    let bed = Bed::new("engine-cohort");
    let slow = Publish {
        rollout: Rollout::four_days(NOW - 2 * DAY),
        ..Publish::stable("1.1.0")
    };
    bed.web.publish(&slow, &["AzWriter"]);
    let gated = |now| bed.check_at("1.0.0", Channel::Stable, Audience::Gated, now);
    assert_eq!(
        gated(NOW),
        Check::UpToDate,
        "30 percent, and this is cohort 50"
    );
    assert_eq!(
        gated(NOW + DAY),
        Check::UpToDate,
        "50 percent are the cohorts 0 to 49"
    );
    assert!(matches!(gated(NOW + 2 * DAY), Check::Available(_)));
    let told = bed.check_at("1.0.0", Channel::Stable, Audience::NotifyOnly, NOW);
    assert_eq!(told, Check::UpToDate);
    assert!(matches!(bed.check("1.0.0"), Check::Available(_)));
}

#[test]
fn a_list_that_is_not_believed_offers_nothing_and_says_why() {
    let bed = Bed::new("engine-refused");
    *bed.web.away.lock().unwrap() = true;
    assert_eq!(failed(bed.check("0")), "kit-update-refused-offline");
    *bed.web.away.lock().unwrap() = false;
    assert_eq!(failed(bed.check("0")), "kit-update-refused-offline", "404");
    std::fs::write(bed.web.folder.join("stable.json"), "<html>").unwrap();
    assert_eq!(failed(bed.check("0")), "kit-update-refused-unreadable");
    bed.forget();
    let forged = Publish {
        key: 2,
        ..Publish::stable("9.9.9")
    };
    bed.web.publish(&forged, &["AzWriter"]);
    assert_eq!(failed(bed.check("0")), "kit-update-refused-unsigned");
    // the list of the beta at the address of the stable channel
    bed.forget();
    let beta = Publish {
        channel: "beta",
        ..Publish::stable("2.0.0")
    };
    bed.web.publish(&beta, &["AzWriter"]);
    std::fs::rename(
        bed.web.folder.join("beta.json"),
        bed.web.folder.join("stable.json"),
    )
    .unwrap();
    assert_eq!(failed(bed.check("0")), "kit-update-refused-wrong-channel");
    // a newer list was seen: the old one does not come back
    bed.forget();
    let newer = Publish {
        issued: NOW,
        ..Publish::stable("1.1.0")
    };
    bed.web.publish(&newer, &["AzWriter"]);
    assert!(matches!(bed.check("0"), Check::Available(_)));
    bed.forget();
    bed.web.publish(&Publish::stable("1.2.0"), &["AzWriter"]);
    assert_eq!(failed(bed.check("0")), "kit-update-refused-older");
    // marks that cannot be read stop the check: they are what refuses an old list
    bed.forget();
    bed.web.publish(&newer, &["AzWriter"]);
    let marks = bed.paths.marks(Channel::Stable).list_file();
    std::fs::write(&marks, "{").unwrap();
    assert_eq!(failed(bed.check("0")), "kit-update-refused-record");
}

#[test]
fn a_file_or_a_record_that_was_changed_is_not_installed() {
    let bed = Bed::new("engine-changed");
    bed.web
        .publish(&Publish::stable("1.0.0"), &["AzWriter", "AzMail"]);
    let release = bed.offer("0");
    let path = bed.stage(&release).unwrap().path().to_path_buf();
    // another app's record for this file, and this record for another version
    assert_eq!(
        key_of(bed.verify("azmail", &path, &release)),
        "kit-update-refused-damaged"
    );
    let relabelled = Release {
        version: "6.6.6".to_string(),
        ..release.clone()
    };
    assert_eq!(
        key_of(bed.verify("azwriter", &path, &relabelled)),
        "kit-update-refused-unreadable"
    );
    let unsigned = Release {
        proof: None,
        ..release.clone()
    };
    assert_eq!(
        key_of(bed.verify("azwriter", &path, &unsigned)),
        "kit-update-refused-unsigned"
    );
    assert_eq!(key_of(bed.stage(&unsigned)), "kit-update-refused-unsigned");
    // an address of somebody else: it only carries, and what it carries is not the file
    std::fs::remove_file(&path).unwrap();
    std::fs::write(bed.web.folder.join("evil"), "evil").unwrap();
    let elsewhere = Release {
        download_url: "https://mirror.example/evil".to_string(),
        ..release.clone()
    };
    assert_eq!(key_of(bed.stage(&elsewhere)), "kit-update-refused-offline");
    // the same with the right one as the second source
    let mirrored = Release {
        mirrors: vec![release.download_url.clone()],
        ..elsewhere
    };
    let verified = bed.stage(&mirrored).unwrap();
    std::fs::write(verified.path(), "changed").unwrap();
    assert_eq!(
        key_of(bed.verify("azwriter", verified.path(), &release)),
        "kit-update-refused-damaged"
    );
}

#[test]
fn what_was_installed_once_is_the_floor() {
    let bed = Bed::new("engine-floor");
    bed.web.publish(&Publish::stable("1.0.0"), &["AzWriter"]);
    let old = bed.offer("0");
    bed.stage(&old).unwrap();
    bed.forget();
    let newer = Publish {
        issued: NOW,
        ..Publish::stable("1.1.0")
    };
    bed.web.publish(&newer, &["AzWriter"]);
    let new = bed.offer("1.0.0");
    bed.stage(&new).unwrap();
    // A process that puts the old, genuine record back gets nothing installed.
    assert_eq!(key_of(bed.stage(&old)), "kit-update-refused-older");
}

/// The first source stands still, honest or not: the second one has the version with the repair.
#[test]
fn the_newest_list_of_all_sources_counts() {
    let bed = Bed::new("engine-still");
    let old = Publish::stable("1.0.0");
    let new = Publish {
        issued: NOW,
        ..Publish::stable("1.0.1")
    };
    let at = |name: &str| bed.web.folder.join(name);
    bed.web.publish(&new, &["AzWriter"]);
    std::fs::rename(at("stable.json"), at("second.json")).unwrap();
    bed.web.publish(&old, &["AzWriter"]);
    let marks = bed.paths.marks(Channel::Stable);
    let q = CheckRequest {
        app: "azwriter",
        manifest_url: "",
        policy: &bed.policy,
        current_version: "1.0.0",
        channel: Channel::Stable,
        marks: &marks,
        cohort: 0,
        audience: Audience::Tester,
    };
    let first = Source::beside("https://mirror.example/stable.json");
    let second = Source::beside("https://mirror.example/second.json");
    let trust = trust_of(&roots()).unwrap();
    let newest = |sources: &[Source]| {
        let engine = ListEngine::new(&bed.web, &bed.kept);
        let seen = Marks::read(&marks).unwrap();
        let (_, opened) = engine.open(&q, sources, &trust, &seen, NOW).unwrap();
        opened.list.releases[0].version.clone()
    };
    assert_eq!(newest(&[first.clone()]), "1.0.0");
    assert_eq!(newest(&[first.clone(), second.clone()]), "1.0.1");
    assert_eq!(newest(&[second.clone(), first.clone()]), "1.0.1");
    let away = Source::beside("https://mirror.example/away.json");
    assert_eq!(newest(&[away, second]), "1.0.1");
    assert_eq!(
        bed.web.count("stable.json"),
        1,
        "each list is kept for a minute"
    );
}

/// The person leaves the beta while its update is still on the way.
#[test]
fn a_beta_is_not_installed_as_a_stable_version() {
    let bed = Bed::new("engine-channel");
    let beta = Publish {
        channel: "beta",
        ..Publish::stable("2.0.0-beta.1")
    };
    bed.web.publish(&beta, &["AzWriter"]);
    let found = bed.check_at("1.0.0", Channel::Beta, Audience::Tester, NOW);
    let Check::Available(release) = found else {
        panic!("{found:?}");
    };
    assert_eq!(
        key_of(bed.stage(&release)),
        "kit-update-refused-wrong-channel"
    );
    let relabelled = Release {
        channel: "stable".into(),
        ..release
    };
    assert_eq!(
        key_of(bed.stage(&relabelled)),
        "kit-update-refused-wrong-channel"
    );
    let marks = Marks::read(&bed.paths.marks(Channel::Stable)).unwrap();
    assert_eq!(
        marks.version, "",
        "its number is no mark of the stable channel"
    );
}

#[test]
fn our_own_address_brings_the_second_source_and_a_persons_does_not() {
    let ours = sources_of("https://azlin.io/dl/updates/stable.json", "stable");
    assert_eq!(ours.len(), 2);
    let names: Vec<String> = ours.iter().map(|s| s.list_url("x", "stable")).collect();
    assert_eq!(names[0], "https://azlin.io/dl/updates/stable.json");
    assert!(names[1].starts_with("https://github.com/"), "{names:?}");
    assert_eq!(
        sources_of("https://mirror.example/stable.json", "stable").len(),
        1
    );
}

/// azlin-appkit-config checks the form of a root key without this library: the two agree.
#[test]
fn a_root_key_of_the_config_is_one_of_the_library() {
    use azul_app_release::pins::RootPin;
    let good = roots().as_text();
    for text in [
        good.clone(),
        good.to_uppercase(),
        good.replacen("1:3", "01:3", 1),
        good.replacen("1:3", "0:3", 1),
        good.replacen("1:3", "1:70000", 1),
        good.replacen("1:3", "1:65535", 1),
        good.replacen("1:3", "9999999999999999:3", 1),
        format!("{good}:"),
        format!("{good}0"),
        String::from("1:3"),
        String::new(),
    ] {
        let here = RootKeys::parse(&text).is_ok();
        assert_eq!(here, RootPin::parse(&text).is_ok(), "{text:?}");
        assert_eq!(here, text == good || text.contains(":65535:"), "{text:?}");
    }
}

#[test]
fn a_refusal_travels_as_the_key_of_its_sentence() {
    let text = refused(&Refusal::new(Why::Older, "0.9 is older than 1.0: really"));
    assert_eq!(refusal_key(&text), Some("kit-update-refused-older"));
    for other in [
        "",
        "disk full",
        "kit-update-refused-nothing: x",
        "kit-update-now",
    ] {
        assert_eq!(refusal_key(other), None, "{other:?}");
    }
}
