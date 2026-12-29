//! Tests of the list of the computers that open the secrets repo.

use std::sync::Arc;

use azlin_proto::pins::gate::kit::{Debt, Gate};
use azlin_proto::pins::gate::{Allow, Needle, Root};

use super::super::config::CtlConfig;
use super::super::keychain::tests::{run_with, Counting};
use super::super::out::{kind_of, NOT_FOUND, REFUSED};
use super::*;

/// A computer of the operator with its keychain and its configuration folder.
struct Computer {
    dir: tempfile::TempDir,
    store: Arc<Counting>,
}

impl Computer {
    fn new() -> Computer {
        Computer {
            dir: tempfile::tempdir().expect("a folder"),
            store: Arc::default(),
        }
    }

    /// `f` as a command on this computer.
    fn does<R>(&self, f: impl FnOnce() -> R) -> R {
        let (_run, _entered) = crate::ctx::begin(run_with(&self.store, self.dir.path()));
        f()
    }
}

/// A secrets repo in a folder that several computers use, as a stick or a remote would be.
struct Repo {
    dir: tempfile::TempDir,
}

const TOKEN: &str = "trial/cloudflare.token";

impl Repo {
    fn new() -> Repo {
        let dir = tempfile::tempdir().expect("a folder");
        secrets::init_repo(dir.path()).expect("a git repo");
        Repo { dir }
    }

    fn at(&self) -> &Path {
        self.dir.path()
    }

    fn cfg(&self) -> CtlConfig {
        let mut cfg = CtlConfig::default();
        cfg.secrets.repo = Some(self.at().display().to_string());
        cfg
    }

    /// What `secrets init` answers: this computer's public key.
    fn init(&self) -> String {
        secrets::init(&mut self.cfg(), false)
            .expect("secrets init")
            .public_key
    }

    fn set(&self, token: &str) -> anyhow::Result<()> {
        secrets::set(&self.cfg(), TOKEN, token)
    }

    fn token(&self) -> anyhow::Result<String> {
        secrets::get(&self.cfg(), TOKEN)
    }

    fn list(&self) -> String {
        std::fs::read_to_string(self.at().join(LIST)).expect("the list")
    }

    /// What a push of somebody else brings.
    fn pushed(&self, list: &str) {
        std::fs::write(self.at().join(LIST), list).expect("the list");
    }

    fn sealed(&self) -> Vec<u8> {
        std::fs::read(self.at().join("trial/cloudflare.yaml.age")).expect("the file")
    }
}

fn refused<T>(r: anyhow::Result<T>) -> String {
    let Err(e) = r else {
        panic!("files were sealed for a list that nobody accepted")
    };
    assert_eq!(kind_of(&e), REFUSED, "{e:#}");
    format!("{e:#}")
}

/// Somebody who can push to the remote adds his key. The next secret would open for him, and so would the
/// next export of the control database.
#[test]
fn a_key_that_somebody_added_in_the_repo_opens_no_new_secret() {
    let (operator, repo) = (Computer::new(), Repo::new());
    let thief = Identity::generate();
    operator.does(|| {
        repo.init();
        repo.set("the first token").expect("set");
        let before = repo.sealed();
        repo.pushed(&format!("{}{}\n", repo.list(), thief.public()));

        let why = refused(repo.set("the new token"));
        assert!(why.contains("azctl secrets accept-recipients"), "{why}");
        let values = [("cloudflare.token".to_string(), "x".to_string())];
        refused(secrets::fill(&repo.cfg(), "trial", &values, "fill"));
        // what `backup export`, a new server's node.toml and the servers' row use
        refused(secrets::encrypt(repo.at(), b"an export"));
        refused(secrets::recipient_lines(repo.at()));
        refused(secrets::recipients_row(repo.at()));
        refused(secrets::rotate_identity(&repo.cfg(), true, false));
        assert_eq!(repo.sealed(), before, "the file is as it was");
        assert_eq!(repo.token().expect("it still opens"), "the first token");
        assert_eq!(show(repo.at()).expect("shown").state, State::Waiting);
    });
}

/// The same when this computer knows a second one already, which is the case with a list of its own.
#[test]
fn a_change_of_a_known_list_is_told_and_stops_every_seal() {
    let (operator, repo) = (Computer::new(), Repo::new());
    let (second, thief) = (Identity::generate(), Identity::generate());
    operator.does(|| {
        let own = repo.init();
        secrets::add_recipient(&repo.cfg(), &second.public()).expect("the second computer");
        repo.set("a token").expect("set");
        let good = repo.list();
        for list in [
            // a third key, also one that hides on a line of ours
            format!("{good}{}\n", thief.public()),
            format!("{own} {}\n{}\n", thief.public(), second.public()),
            // the second computer is locked out
            format!("{own}\n"),
            // this one is locked out
            format!("{}\n", second.public()),
            String::new(),
        ] {
            repo.pushed(&list);
            refused(repo.set("the new token"));
            assert_eq!(show(repo.at()).expect("shown").state, State::Changed);
        }
        // the order and a comment make no other list
        repo.pushed(&format!("# mine\n{}\n\n{own}\n", second.public()));
        repo.set("the new token").expect("the same computers");
    });
}

/// `add-recipient` is a yes to the key it names, not to what else is new on the list.
#[test]
fn adding_one_key_accepts_no_other() {
    let (operator, repo) = (Computer::new(), Repo::new());
    let (second, thief) = (Identity::generate(), Identity::generate());
    operator.does(|| {
        repo.init();
        let own = repo.list();
        for planted in [
            format!("{own}{}\n", thief.public()),
            // the wanted key and the thief's on one line
            format!("{own}{} {}\n", second.public(), thief.public()),
        ] {
            repo.pushed(&planted);
            refused(secrets::add_recipient(&repo.cfg(), &second.public()));
            assert_eq!(repo.list(), planted, "the list is as it was");
        }
        // the second computer put its own line there: that is the key the operator names
        repo.pushed(&format!("{own}{}\n", second.public()));
        secrets::add_recipient(&repo.cfg(), &second.public()).expect("the named key");
        assert!(secrets::decrypt_with(&second, &repo.sealed()).is_ok());
    });
}

/// Two computers of the operator: the second asks for the access, the first gives it, and the second
/// takes the list by the fingerprint that the first one shows.
#[test]
fn a_second_computer_takes_the_list_by_its_fingerprint() {
    let (first, second, repo) = (Computer::new(), Computer::new(), Repo::new());
    first.does(|| {
        repo.init();
        repo.set("a token").expect("set");
    });
    let key = second.does(|| {
        let key = repo.init();
        assert!(repo.token().is_err(), "it was given nothing yet");
        // it cannot open the file, so it cannot change it either
        assert!(repo.set("its own token").is_err());
        // and it seals no new file for a list that it did not accept
        refused(secrets::set(&repo.cfg(), "trial/another.token", "its own"));
        key
    });
    let list = first.does(|| {
        refused(repo.set("not before the second one is accepted"));
        secrets::add_recipient(&repo.cfg(), &key).expect("the access");
        show(repo.at()).expect("shown")
    });
    assert_eq!(list.state, State::Accepted);
    second.does(|| {
        assert_eq!(repo.token().expect("it opens"), "a token");
        assert_eq!(show(repo.at()).expect("shown").state, State::Waiting);
        refused(accept(repo.at(), &"0".repeat(64)));
        refused(repo.set("still not accepted"));
        accept(repo.at(), &list.fingerprint).expect("the same list");
        repo.set("a newer token").expect("set");
    });
    first.does(|| assert_eq!(repo.token().expect("it opens"), "a newer token"));
}

/// The list changes between the look at it and the yes.
#[test]
fn the_yes_counts_for_the_list_that_was_looked_at() {
    let (operator, repo) = (Computer::new(), Repo::new());
    let (second, thief) = (Identity::generate(), Identity::generate());
    operator.does(|| {
        repo.init();
        repo.pushed(&format!("{}{}\n", repo.list(), second.public()));
        let looked_at = show(repo.at()).expect("shown").fingerprint;
        repo.pushed(&format!("{}{}\n", repo.list(), thief.public()));
        refused(accept(repo.at(), &looked_at));
        refused(repo.set("the new token"));
        // and a list without this computer is not taken at all
        repo.pushed(&format!("{}\n", second.public()));
        let without = show(repo.at()).expect("shown").fingerprint;
        refused(accept(repo.at(), &without));
    });
}

/// Somebody empties the list and waits for `secrets init`, which would begin a new one with this key alone.
#[test]
fn an_emptied_list_is_no_new_repo() {
    let (operator, repo) = (Computer::new(), Repo::new());
    operator.does(|| {
        repo.init();
        secrets::add_recipient(&repo.cfg(), &Identity::generate().public()).expect("added");
        repo.pushed("");
        refused(secrets::init(&mut repo.cfg(), false));
        assert_eq!(repo.list(), "", "nothing is written into it");
        let e = secrets::remove_recipient(&repo.cfg(), &Identity::generate().public())
            .expect_err("it is not on the list");
        assert_eq!(kind_of(&e), NOT_FOUND, "{e:#}");
    });
}

#[test]
fn a_kept_list_that_does_not_read_is_not_no_list() {
    let (operator, repo) = (Computer::new(), Repo::new());
    operator.does(|| {
        repo.init();
        let kept = kept_path();
        std::fs::create_dir_all(kept.parent().expect("a folder")).expect("the folder");
        std::fs::write(kept, b"{").expect("the file");
        assert!(repo.set("a token").is_err());
    });
}

/// The list is read in one module, which gives it out as [`Accepted`] when it counts.
#[test]
fn the_list_of_the_secrets_repo_is_read_in_one_module() {
    // the name of the file as a string, or the constant with it
    let reads = |line: &str| {
        line.matches("age-recipients\"").count() + line.matches("sealed_to::LIST").count()
    };
    Gate {
        name: "a read of the list of the secrets repo beside sealed_to.rs, which compares it with the one this computer keeps",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::line(
            "secrets-list",
            reads,
            &[
                "let text = std::fs::read_to_string(repo.join(\".age-recipients\"))?;",
                "let text = std::fs::read_to_string(repo.join(sealed_to::LIST))?;",
            ],
            &["let to = Accepted::of(&repo, &Knows::here()?)?;"],
        )],
        allows: &[
            Allow::file(
                "iso/crates/azctl/src/ctl/sealed_to.rs",
                "the module that compares the list with the one this computer keeps",
            ),
            Allow::exactly(
                "iso/crates/azctl/src/ctl/secrets.rs",
                "secrets-list",
                1,
                "names the files that a commit takes; the list is not read",
            ),
        ],
        debt: Debt::None,
    }
    .run();
}
