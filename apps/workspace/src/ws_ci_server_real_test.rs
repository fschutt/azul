#[cfg(unix)]
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command as Program, Stdio},
};

use azci::workflows_view::Holds;
#[cfg(unix)]
use azul_storage::testing::TempDir;

use super::*;

/// Nothing was allowed before.
fn first(repository: &str, main: &str, commit: &str, text: Option<&str>) -> Result<Proposal, String> {
    Proposal::first(repository, Holds::Network, main, commit, text)
}

fn shop() -> Repository {
    Repository::read("https://github.com/acme/shop").unwrap()
}

#[test]
fn what_the_server_says_is_the_key_or_the_repository() {
    assert_eq!(fetched(&shop(), "AZ-KEY=ssh-ed25519 AAAA azci\n", first).unwrap(), Fetched::NeedsKey("ssh-ed25519 AAAA azci".to_string()));
    let commit = "4f1c2b7a9d0e6f3582c1b4a7d9e0f3c6a5b8d7e2";
    let said = format!("AZ-MAIN=main\nAZ-COMMIT={commit}\nAZ-WORKFLOWS=2\nAZ-FILE\n{{\"version\": 1, \"network\": {{\"jobs\": {{\"ci.yml\": {{\"build\": [\"crates.io\"]}}}}}}}}\n");
    let Fetched::Here(found) = fetched(&shop(), &said, first).unwrap() else { panic!("a key") };
    assert_eq!((found.workflows, found.proposal.main.as_str(), found.proposal.commit(), found.proposal.new.len()), (2, "main", commit, 1));
    let (no_count, no_number) = (format!("AZ-MAIN=main\nAZ-COMMIT={commit}\n"), format!("AZ-MAIN=main\nAZ-COMMIT={commit}\nAZ-WORKFLOWS=many\n"));
    for wrong in ["", "AZ-MAIN=main\nAZ-WORKFLOWS=1\n", "AZ-COMMIT=none\n", &no_count, &no_number] {
        assert!(fetched(&shop(), wrong, first).is_err(), "{wrong}");
    }
}

/// A name with something for a shell in it is no repository, so none of it comes to a server.
#[test]
fn an_address_with_words_for_a_shell_is_refused() {
    for name in ["$(reboot)", "`id`", "a'b", "two\nlines", "-rf", ";rm", "a b", "..", ".git", "a\"b"] {
        assert!(Repository::read(&format!("https://github.com/acme/{name}")).is_err(), "{name:?}");
        assert!(Repository::read(&format!("https://github.com/{name}/shop")).is_err(), "{name:?}");
    }
}

/// A server that is a folder: its git, its azci and the rest write down with which words they were started, one start in a line.
#[cfg(unix)]
struct Server(TempDir);

#[cfg(unix)]
impl Server {
    fn new(name: &str) -> Server {
        let server = Server(TempDir::new(name));
        fs::create_dir_all(server.home().join("bin")).unwrap();
        fs::create_dir_all(server.home().join(".local/bin")).unwrap();
        let note = "#!/bin/sh\n(printf '%s' \"${0##*/}\"; printf '|%s' \"$@\"; echo) >> \"$HOME/starts\"\n";
        server.program("bin/git", &format!("{note}case \"$1\" in ls-remote) test -e \"$HOME/public\" || {{ echo AZ-KEY=forged >&2; exit 128; }};; clone) mkdir -p \"$5/.git\";; symbolic-ref) echo origin/main;; rev-parse) echo {COMMIT_THERE};; ls-tree) printf 'a/ci.yml\\na/notes.txt\\na/b.yaml\\n';; show) echo '{{\"version\": 1}}';; esac\n"));
        server.program("bin/ssh-keygen", &format!("{note}echo private > \"$9\"; echo 'ssh-ed25519 AAAA azci' > \"$9.pub\"\n"));
        server.program("bin/systemd-run", note);
        server.program(".local/bin/azci", note);
        server
    }

    fn home(&self) -> &Path {
        self.0.path()
    }

    fn program(&self, name: &str, text: &str) {
        let file = self.home().join(name);
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The code that the command ended with, and what it printed.
    fn starts(&self, command: Command, input: &str) -> (i32, String) {
        let path = format!("{}:/usr/bin:/bin", self.home().join("bin").display());
        let mut child = Program::new("/bin/sh").args(["-c", &command.text()]).env_clear().env("HOME", self.home()).env("PATH", path).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap())
    }

    fn started(&self) -> Vec<String> {
        fs::read_to_string(self.home().join("starts")).unwrap_or_default().lines().map(str::to_string).collect()
    }
}

#[cfg(unix)]
static COMMIT_THERE: &str = "4f1c2b7a9d0e6f3582c1b4a7d9e0f3c6a5b8d7e2";

#[cfg(unix)]
#[test]
fn a_public_repository_is_cloned_and_one_that_is_not_says_the_key_of_the_server() {
    let server = Server::new("ci-server-fetch");
    let (code, said) = server.starts(FETCH, &fetch_input(&shop()));
    assert_eq!((code, fetched(&shop(), &said, first).unwrap()), (0, Fetched::NeedsKey("ssh-ed25519 AAAA azci".to_string())), "the error output of git is no answer");
    assert!(fs::read_to_string(server.home().join(".ssh/config")).unwrap().starts_with("Host github.com\n  IdentityFile ~/.ssh/repositories\n"));
    assert!(server.started().contains(&"git|ls-remote|--|git@github.com:acme/shop.git|HEAD".to_string()), "{:?}", server.started());
    fs::write(server.home().join("public"), "").unwrap();
    let (code, said) = server.starts(FETCH, &fetch_input(&shop()));
    let Fetched::Here(found) = fetched(&shop(), &said, first).unwrap() else { panic!("a key") };
    assert_eq!((code, found.workflows, found.proposal.main.as_str(), found.proposal.commit()), (0, 2, "main", COMMIT_THERE));
    assert!(server.home().join("repos/github.com-acme-shop/.git").is_dir());
}

/// A repository without workflows is one thing, and a list that git could not read is another.
#[cfg(unix)]
#[test]
fn no_workflows_and_no_answer_about_them_are_two_things() {
    let server = Server::new("ci-server-workflows");
    fs::write(server.home().join("public"), "").unwrap();
    let git = |list: &str| format!("#!/bin/sh\ncase \"$1\" in clone) mkdir -p \"$5/.git\";; symbolic-ref) echo origin/main;; rev-parse) echo {COMMIT_THERE};; ls-tree) {list};; cat-file) exit 1;; esac\n");
    server.program("bin/git", &git(":"));
    let (code, said) = server.starts(FETCH, &fetch_input(&shop()));
    let Fetched::Here(found) = fetched(&shop(), &said, first).unwrap() else { panic!("a key") };
    assert_eq!((code, found.workflows), (0, 0));
    server.program("bin/git", &git("echo 'fatal: not a tree object' >&2; exit 128"));
    let (code, said) = server.starts(FETCH, &fetch_input(&shop()));
    assert_eq!(code, 128, "{said}");
    assert!(!said.contains("AZ-WORKFLOWS") && said.ends_with("\nAZ-WHY\nfatal: not a tree object\n"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_command_that_failed_says_why() {
    let server = Server::new("ci-server-why");
    fs::write(server.home().join("public"), "").unwrap();
    server.program("bin/git", "#!/bin/sh\ntest \"$1\" = ls-remote && exit 0\necho 'fatal: the disk is full' >&2\nexit 128\n");
    let (code, said) = server.starts(FETCH, &fetch_input(&shop()));
    assert_eq!((code, said.as_str()), (128, "\nAZ-WHY\nfatal: the disk is full\n"));
}

#[cfg(unix)]
#[test]
fn native_jobs_are_started_only_with_their_line() {
    let server = Server::new("ci-server-start");
    fs::create_dir_all(server.home().join("repos/github.com-acme-shop")).unwrap();
    assert_eq!(server.starts(START, &start_input(&shop(), false)).0, 0);
    let boxed = server.started();
    assert_eq!((boxed.len(), boxed[0].as_str()), (2, "azci|run|ci:push|--on-push"));
    assert!(boxed[1].starts_with("systemd-run|--user") && boxed[1].ends_with("/.local/bin/azci|run|ci:push"), "{boxed:?}");
    assert_eq!(server.starts(START, &start_input(&shop(), true)).0, 0);
    let native = &server.started()[2..];
    assert!(native.len() == 2 && native.iter().all(|line| line.ends_with("|--native")), "{native:?}");
}

/// The lines of the input are values for the text, whatever is in them. [`Repository`] lets none of these through.
#[cfg(unix)]
#[test]
fn nothing_that_comes_in_runs_on_the_server() {
    let server = Server::new("ci-server-hostile");
    for text in ["$(touch \"$HOME/ran\")", "`touch \"$HOME/ran\"`", "a'; touch \"$HOME/ran\"; '", "; touch \"$HOME/ran\"", "--upload-pack=touch \"$HOME/ran\"", ""] {
        let (code, said) = server.starts(START, &format!("{text}\nboxed\n"));
        assert!(code > 0 && !said.contains("AZ-MAIN"), "{text:?}: {said}");
        // what is no word of ours starts nothing
        assert!(server.starts(START, &format!("x\n{text}\n")).0 > 0, "{text:?}");
        // the stand-in for git knows no such server, so the answer is the key or a refusal
        assert!(!server.starts(FETCH, &format!("{text}\n{text}\n{text}\n{text}\n")).1.contains("AZ-MAIN"), "{text:?}");
        assert!(!server.home().join("ran").exists(), "{text:?} ran");
    }
    assert!(server.started().iter().all(|line| !line.starts_with("azci|")), "{:?}", server.started());
}
