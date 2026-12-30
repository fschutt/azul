//! Installing, updating and going back, with releases of throwaway keys and real packages.

use std::sync::Mutex;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    anchors::UpdatePolicy,
    update::{
        engine::{refusal_key, ListEngine},
        testkit::{roots, Publish, Web, LIST, NOW},
        Audience, Check, CheckRequest,
    },
};

struct Bed {
    dir: TempDir,
    web: Web,
    paths: AppPaths,
}

impl Bed {
    fn new(what: &str) -> Bed {
        let dir = TempDir::new(what);
        let home = dir.path().join(".azlin");
        Bed {
            web: Web::at(&dir.path().join("web")),
            paths: AppPaths::new(&home, &home.join("apps"), "azwriter"),
            dir,
        }
    }

    /// Publishes `version`, and fetches it as a client does.
    fn fetched(&self, version: &str, installed: &str) -> (Verified, Release) {
        self.web.publish(&Publish::stable(version), &["AzWriter"]);
        let (kept, marks) = (Mutex::default(), self.paths.marks(Channel::Stable));
        let engine = ListEngine::new(&self.web, &kept);
        let url = LIST.replace("{channel}", "stable");
        let q = CheckRequest {
            app: "azwriter",
            manifest_url: &url,
            policy: &UpdatePolicy::Signed(roots()),
            current_version: installed,
            channel: Channel::Stable,
            marks: &marks,
            cohort: 0,
            audience: Audience::Tester,
        };
        let Check::Available(release) = engine.check(&q, &roots(), NOW) else {
            panic!("{version} is not offered");
        };
        let staging = self.paths.staging();
        let verified = engine.stage("azwriter", &release, &staging, &roots(), &marks, NOW);
        (verified.unwrap(), release)
    }

    fn installing(&self, now_unix: u64) -> Installing<'_> {
        Installing {
            paths: &self.paths,
            name: "AzWriter",
            program: "AzWriter",
            channel: Channel::Stable,
            now_unix,
        }
    }

    fn install(&self, version: &str, installed: &str, now: u64) -> Registration {
        let (verified, release) = self.fetched(version, installed);
        place(&self.installing(now), &verified, &release).unwrap()
    }

    fn registered(&self) -> Registration {
        read_json(&self.paths.registration()).unwrap()
    }
}

/// What the installed program says.
fn says(registration: &Registration) -> String {
    let text = std::fs::read_to_string(&registration.binary).unwrap();
    text.lines()
        .last()
        .unwrap()
        .trim_start_matches("echo ")
        .to_string()
}

fn key(refused: Result<impl Sized, String>) -> String {
    let why = refused.err().expect("it worked");
    refusal_key(&why).map_or(why, str::to_string)
}

#[test]
fn a_package_is_installed_updated_and_taken_back() {
    let bed = Bed::new("install");
    let first = bed.install("1.0.0", "0", 10);
    assert_eq!(says(&first), "AzWriter 1.0.0");
    assert!(first.binary.ends_with("AzWriter-program") && first.managed && first.size_bytes > 0);
    assert_eq!(
        (
            first.name.as_str(),
            first.key.as_str(),
            first.channel.as_str()
        ),
        ("AzWriter", "azwriter", "stable")
    );
    assert_eq!(previous_release(&bed.paths), None);
    let second = bed.install("1.1.0", "1.0.0", 20);
    assert_eq!(
        (says(&second), second.updated_unix),
        ("AzWriter 1.1.0".into(), 20)
    );
    assert_eq!(
        second.binary, first.binary,
        "the program stays where the shortcuts point to"
    );
    assert_eq!(bed.registered(), second);
    let kept = previous_release(&bed.paths).unwrap();
    assert_eq!(kept.version, "1.0.0");
    assert!(kept.proof.is_some() && kept.program == "AzWriter-program");

    let (left, back) = revert(&bed.paths, "AzWriter", 30).unwrap();
    assert_eq!(
        (left.as_str(), says(&back)),
        ("1.1.0", "AzWriter 1.0.0".into())
    );
    assert_eq!(
        (bed.registered(), back.channel.as_str()),
        (back.clone(), "stable")
    );
    assert_eq!(previous_release(&bed.paths), None);
    assert_eq!(
        key(revert(&bed.paths, "AzWriter", 31)),
        "kit-update-refused-no-previous"
    );
}

#[test]
fn a_kept_version_that_was_changed_does_not_come_back() {
    let bed = Bed::new("install-changed");
    bed.install("1.0.0", "0", 10);
    let second = bed.install("1.1.0", "1.0.0", 20);
    let words = bed.paths.prev().join("share/words.txt");
    std::fs::write(&words, "other words").unwrap();
    assert_eq!(
        key(revert(&bed.paths, "AzWriter", 30)),
        "kit-update-refused-changed"
    );
    std::fs::remove_file(bed.paths.prev().join(FILES_FILE)).unwrap();
    assert_eq!(
        key(revert(&bed.paths, "AzWriter", 30)),
        "kit-update-refused-changed"
    );
    assert_eq!(
        (says(&bed.registered()), bed.registered()),
        ("AzWriter 1.1.0".into(), second)
    );
}

/// REVIEW Y6: a process of the user swaps the file between the check and the install.
#[test]
fn y6_a_file_swapped_after_the_check_is_not_installed() {
    let bed = Bed::new("install-swapped");
    let first = bed.install("1.0.0", "0", 10);
    let (verified, release) = bed.fetched("1.1.0", "1.0.0");
    let evil =
        crate::update::testkit::package(&[("AzWriter-program".into(), 0o755, "evil".into())]);
    std::fs::write(verified.path(), evil).unwrap();
    let refused = place(&bed.installing(20), &verified, &release);
    assert_eq!(key(refused), "kit-update-refused-damaged");
    assert_eq!(
        (says(&bed.registered()), bed.registered()),
        ("AzWriter 1.0.0".into(), first)
    );
    assert!(
        !bed.paths.install.join(".azlin-update").exists(),
        "nothing of it stays"
    );

    // the same for the bare program of a test build
    let bare = bed.dir.path().join("bare");
    std::fs::write(&bare, "echo bare").unwrap();
    let verified = Verified::of(bare.clone()).unwrap();
    std::fs::write(&bare, "echo evil").unwrap();
    let release = Release {
        version: "1.2.0".into(),
        ..Release::default()
    };
    let refused = place(&bed.installing(20), &verified, &release);
    assert_eq!(key(refused), "kit-update-refused-damaged");
    let placed = place(&bed.installing(20), &Verified::of(bare).unwrap(), &release).unwrap();
    assert!(placed.binary.ends_with("AzWriter") && says(&placed) == "evil");
}

#[test]
fn an_install_that_stopped_before_it_was_registered_is_registered_at_the_next_start() {
    let bed = Bed::new("install-stopped");
    let first = bed.install("1.0.0", "0", 10);
    let second = bed.install("1.1.0", "1.0.0", 20);
    // the versions changed places, and then the process was gone
    write_json(&bed.paths.registration(), &first).unwrap();
    settle(&bed.paths);
    assert_eq!(
        bed.registered(),
        Registration {
            updated_unix: 10,
            ..second.clone()
        }
    );
    // a copy that this manager did not install stays as it registered itself
    let other = Registration {
        managed: false,
        version: "0.1".into(),
        ..first
    };
    write_json(&bed.paths.registration(), &other).unwrap();
    settle(&bed.paths);
    assert_eq!(bed.registered(), other);
}

/// Two AzWorkspace processes see one "Update now": the second one finds the version in place and does not make it the one to go back to.
#[test]
fn the_same_version_twice_keeps_the_one_before() {
    let bed = Bed::new("install-twice");
    bed.install("1.0.0", "0", 10);
    let (verified, release) = bed.fetched("1.1.0", "1.0.0");
    let first = place(&bed.installing(20), &verified, &release).unwrap();
    let second = place(&bed.installing(21), &verified, &release).unwrap();
    assert_eq!(
        (second.version.as_str(), &second.binary),
        ("1.1.0", &first.binary)
    );
    assert_eq!(previous_release(&bed.paths).unwrap().version, "1.0.0");
    // one that was damaged is put in place again
    std::fs::write(&first.binary, "broken").unwrap();
    let again = place(&bed.installing(22), &verified, &release).unwrap();
    assert_eq!(says(&again), "AzWriter 1.1.0");
}

/// Every app of the catalog is looked at when AzWorkspace starts, also one whose name is a folder of the person.
#[test]
fn a_folder_of_the_person_is_left_alone() {
    let bed = Bed::new("install-persons");
    for name in ["old", "next", "replaced"] {
        std::fs::create_dir_all(bed.paths.install.join(name)).unwrap();
        std::fs::write(bed.paths.install.join(name).join("letter.txt"), name).unwrap();
    }
    settle(&bed.paths);
    remove_versions(&bed.paths, &lock(&bed.paths).unwrap()).unwrap();
    for name in ["old", "next", "replaced"] {
        assert!(
            bed.paths.install.join(name).join("letter.txt").is_file(),
            "{name}"
        );
    }
}

#[test]
fn one_install_of_an_app_at_a_time() {
    let bed = Bed::new("install-lock");
    let (verified, release) = bed.fetched("1.0.0", "0");
    let held = lock(&bed.paths).unwrap();
    assert_eq!(
        key(place(&bed.installing(1), &verified, &release)),
        "kit-update-refused-busy"
    );
    assert_eq!(
        key(revert(&bed.paths, "AzWriter", 1)),
        "kit-update-refused-busy"
    );
    settle(&bed.paths);
    drop(held);
    place(&bed.installing(1), &verified, &release).unwrap();
}

#[test]
fn a_version_that_did_not_start_goes_back_and_is_not_offered_again() {
    let bed = Bed::new("install-did-not-start");
    let paths = &bed.paths;
    bed.install("1.0.0", "0", 10);
    assert_eq!(trial::open(paths), None, "there is nothing to go back to");
    bed.install("1.1.0", "1.0.0", 20);
    let on_trial = trial::open(paths).expect("a trial");
    assert_eq!((on_trial.version.as_str(), on_trial.before.as_str()), ("1.1.0", "1.0.0"));

    // The list of 1.1.0 names a hole that 1.0.0 has.
    let record = paths.current().join(RELEASE_FILE);
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains("safe-from none"));
    std::fs::write(&record, text.replace("safe-from none", "safe-from 1.1.0")).unwrap();

    let (failed, back) = trial::go_back(paths, "AzWriter", &on_trial, 30).unwrap();
    assert_eq!((failed.version.as_str(), failed.back.as_str(), failed.hole), ("1.1.0", "1.0.0", trial::Hole::Known));
    assert_eq!((says(&back), bed.registered()), ("AzWriter 1.0.0".into(), back.clone()));
    assert_eq!(trial::open(paths), None);
    assert!(trial::failed_here(paths, "1.1.0") && !trial::failed_here(paths, "1.2.0"));
    assert_eq!(trial::came_back(paths, "1.0.0").as_ref(), Some(&failed));
    assert_eq!(trial::came_back(paths, "1.1.0"), None);
    trial::told(paths, &failed).unwrap();
    assert_eq!(trial::came_back(paths, "1.0.0"), None);
    assert!(trial::failed_here(paths, "1.1.0"), "read or not, it is not offered");
}

#[test]
fn a_way_back_that_is_refused_leaves_the_new_version() {
    let bed = Bed::new("install-no-way-back");
    bed.install("1.0.0", "0", 10);
    let second = bed.install("1.1.0", "1.0.0", 20);
    let on_trial = trial::open(&bed.paths).unwrap();
    std::fs::write(bed.paths.prev().join("share/words.txt"), "other words").unwrap();
    assert_eq!(key(trial::go_back(&bed.paths, "AzWriter", &on_trial, 30)), "kit-update-refused-changed");
    assert_eq!((says(&bed.registered()), bed.registered()), ("AzWriter 1.1.0".into(), second));
    assert!(!trial::failed_here(&bed.paths, "1.1.0"));
    assert_eq!(trial::open(&bed.paths), Some(on_trial), "the person can try it again");
    trial::close(&bed.paths);
    assert_eq!(trial::open(&bed.paths), None);
}

#[test]
fn a_revert_by_hand_ends_the_trial() {
    let bed = Bed::new("install-revert-trial");
    bed.install("1.0.0", "0", 10);
    bed.install("1.1.0", "1.0.0", 20);
    revert(&bed.paths, "AzWriter", 30).unwrap();
    assert!(trial::files(&bed.paths).iter().all(|file| !file.exists()));
}
