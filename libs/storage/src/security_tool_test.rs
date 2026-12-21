use std::{fs, path::Path, sync::atomic::{AtomicUsize, Ordering}};

use super::*;
use crate::{
    durable::{self, Mode},
    key_file::{self, KeyName, Kept, Reason},
    testing::TempDir,
};

const KEY: &str = "test-key 1\nid=aa11\nsecret=sesame\n";
const ITEM: &str = "mesh/node/aa11";

/// The stand-in for the tool: it takes the same calls, keeps each entry in a file of `$HOME/entries`, writes its arguments and its environment
/// down, and prints an entry in hexadecimal digits when a line end is in it. `$HOME/answer` makes it end with that status, `$HOME/hang` makes
/// it wait as a dialog does, `$HOME/mangle` makes it keep something else.
const STAND_IN: &str = r#"
{ printf '%s ' "$@"; printf '\n'; env; } >> "$HOME/seen"
if [ -f "$HOME/hang" ]; then exec sleep 30; fi
if [ -f "$HOME/answer" ]; then exit "$(cat "$HOME/answer")"; fi
if [ "$1" = -i ]; then read -r line; set -- $line; fi
verb=$1; shift
account= hex=
while [ $# -gt 0 ]; do case $1 in -a) account=$2; shift;; -X) hex=$2; shift;; -s) shift;; esac; shift; done
file="$HOME/entries/$(printf %s "$account" | tr / _)"
case $verb in
add-generic-password) if [ -f "$HOME/mangle" ]; then hex=00; fi; printf %s "$hex" > "$file";;
find-generic-password) [ -f "$file" ] || exit 44; cat "$file"; echo;;
delete-generic-password) [ -f "$file" ] || exit 44; mv "$file" "$HOME/gone";;
*) exit 2;;
esac
"#;

struct Bench {
    dir: TempDir,
}

impl Bench {
    fn new() -> Bench {
        let dir = TempDir::new("security-tool");
        fs::create_dir(dir.path().join("entries")).unwrap();
        fs::write(dir.path().join("tool.sh"), STAND_IN).unwrap();
        Bench { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn tool_when(&self, is_open: Arc<dyn Fn() -> bool + Send + Sync>) -> SecurityTool {
        SecurityTool {
            command: vec!["/bin/sh".into(), self.path("tool.sh").into()],
            home: Some(self.dir.path().to_path_buf()),
            service: String::from("io.azlin.shared"),
            deadline: Duration::from_secs(20),
            held_everywhere: false,
            is_open,
        }
    }

    fn tool(&self) -> SecurityTool {
        self.tool_when(Arc::new(|| true))
    }

    /// What the tool saw of its arguments and its environment, over all calls.
    fn seen(&self) -> String {
        fs::read_to_string(self.path("seen")).unwrap_or_default()
    }
}

#[test]
fn an_entry_goes_in_and_comes_back_whatever_is_in_it() {
    let bench = Bench::new();
    let tool = bench.tool();
    assert_eq!(tool.get(ITEM), Ok(None));
    for secret in [KEY, "line one\nline two \u{e4}\u{1f511}\n", "\n"] {
        tool.set(ITEM, secret).unwrap();
        assert_eq!(tool.get(ITEM).unwrap().as_deref(), Some(secret));
    }
    tool.delete(ITEM).unwrap();
    assert_eq!(tool.get(ITEM), Ok(None));
    tool.delete(ITEM).expect("an entry that is not there");
}

/// The real tool prints an entry as it is when every byte of it can be printed, and in digits otherwise.
#[test]
fn both_forms_of_an_answer_are_read() {
    let read = |answer: &str| text_of(answer.as_bytes()).map(|text| text.to_string());
    assert_eq!(read("a plain token\n").as_deref(), Some("a plain token"));
    assert_eq!(read("610a62\n").as_deref(), Some("a\nb"));
    assert_eq!(read("cafe01\n"), None, "digits of bytes that are no text");
    assert_eq!(read("616263\n").as_deref(), Some("616263"), "`abc` would have come as abc: this is a secret of digits");
    assert_eq!(read("ABCDEF\n").as_deref(), Some("ABCDEF"));
    assert_eq!(read("\n").as_deref(), Some(""));
}

/// The secret is in no argument and no variable, in no form.
#[test]
fn the_secret_goes_over_the_standard_input_only() {
    let bench = Bench::new();
    let tool = bench.tool();
    tool.set(ITEM, KEY).unwrap();
    tool.get(ITEM).unwrap().unwrap();
    let seen = bench.seen();
    let digits = azul_crypto::vectors::encode_hex(b"sesame");
    assert!(seen.starts_with("-i \n") && seen.contains(&format!("find-generic-password -s io.azlin.shared -a {ITEM} -w")), "{seen}");
    assert!(!seen.contains("sesame") && !seen.contains(&digits) && !seen.contains("-X"), "{seen}");
    // the environment is the home folder and what the shell of the stand-in sets itself
    let names: Vec<&str> = seen.lines().filter_map(|line| line.split_once('=').map(|(name, _)| name)).collect();
    assert!(names.contains(&"HOME") && names.iter().all(|name| ["HOME", "PWD", "OLDPWD", "SHLVL", "_"].contains(name)), "{names:?}");
    assert_eq!(SecurityTool::new("io.azlin.shared", Arc::new(|| true)).command, ["/usr/bin/security"]);
}

/// A dialog that nobody answers: the tool is ended at the deadline, and that is a refusal.
#[test]
fn a_tool_that_waits_for_a_person_is_ended_and_counts_as_a_refusal() {
    let bench = Bench::new();
    fs::write(bench.path("hang"), "").unwrap();
    let mut tool = bench.tool();
    tool.deadline = Duration::from_millis(300);
    let start = Instant::now();
    assert_eq!(tool.get(ITEM), Err(KeyringError::Denied));
    assert_eq!(tool.set(ITEM, KEY), Err(KeyringError::Denied));
    assert!(start.elapsed() < Duration::from_secs(15), "it was ended, not waited for");
}

/// A locked keychain would make the tool ask for the password: the tool is not started.
#[test]
fn a_locked_keychain_is_not_asked() {
    let bench = Bench::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let tool = bench.tool_when(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        false
    }));
    assert_eq!(tool.get(ITEM), Err(KeyringError::Denied));
    assert_eq!(tool.set(ITEM, KEY), Err(KeyringError::Denied));
    assert_eq!(tool.delete(ITEM), Err(KeyringError::Denied));
    assert_eq!((asked.load(Ordering::SeqCst), bench.seen()), (3, String::new()));
}

/// Each answer of the system by the exit status of the tool. "Not there" is one of them only.
#[test]
fn the_exit_status_says_what_happened() {
    let bench = Bench::new();
    let tool = bench.tool();
    let low_byte = |status: i32| status.rem_euclid(256).to_string();
    for (status, expected) in [
        (-25300, Ok(None)),
        (-25308, Err(KeyringError::Denied)),
        (-25293, Err(KeyringError::Denied)),
        (-128, Err(KeyringError::Denied)),
        (-25291, Err(KeyringError::Unavailable)),
        (-25307, Err(KeyringError::Unavailable)),
        (-25244, Err(KeyringError::Failed(String::from("the login keychain answered 100")))),
        (1, Err(KeyringError::Failed(String::from("the login keychain answered 1")))),
    ] {
        fs::write(bench.path("answer"), low_byte(status)).unwrap();
        assert_eq!(tool.get(ITEM), expected, "{status}");
        assert!(tool.set(ITEM, KEY).is_err(), "{status}");
    }
}

/// A name with a blank, a quote or a line end would be another line for the interactive mode: it is refused before the tool starts, and so is a
/// secret that is longer than a line.
#[test]
fn a_name_that_is_no_plain_word_and_a_long_secret_are_refused() {
    let bench = Bench::new();
    let tool = bench.tool();
    for name in ["", "a b", "a\nadd-generic-password", "a\"b", "a'b", "a\\b", "-w", "\u{e4}"] {
        assert!(matches!(tool.set(name, KEY), Err(KeyringError::Failed(_))), "{name:?}");
        assert!(matches!(tool.get(name), Err(KeyringError::Failed(_))), "{name:?}");
    }
    let error = tool.set(ITEM, &"x".repeat(MAX_LINE)).unwrap_err();
    assert!(matches!(&error, KeyringError::Failed(why) if !why.contains("xx")), "{error}");
    assert_eq!(bench.seen(), "");
}

fn check(text: &str) -> Result<KeyName, String> {
    text.starts_with("test-key 1\n").then(|| KeyName { item: ITEM.to_string(), id: "aa11".to_string() }).ok_or_else(|| "this is no key".to_string())
}

fn key_file_in(bench: &Bench) -> PathBuf {
    let path = bench.path("node.key");
    durable::replace(&path, KEY.as_bytes(), Mode::Private).unwrap();
    path
}

fn time_passes(path: &Path) {
    let before = std::time::SystemTime::now() - 2 * key_file::CONFIRM_AFTER;
    fs::File::options().write(true).open(path).unwrap().set_modified(before).unwrap();
}

/// The whole move of a key file through the tool, and the way back.
#[test]
fn a_key_file_moves_through_the_tool_and_back() {
    let bench = Bench::new();
    let tool = bench.tool();
    let path = key_file_in(&bench);
    assert_eq!(key_file::load(&tool, &path, &check).unwrap().unwrap().kept, Kept::File(Reason::Moving));
    time_passes(&path);
    assert_eq!(key_file::load(&tool, &path, &check).unwrap().unwrap().kept, Kept::Keyring);
    assert!(!fs::read_to_string(&path).unwrap().contains("sesame"));
    assert_eq!(key_file::load(&tool, &path, &check).unwrap().unwrap().text.expose(), KEY);
    assert!(key_file::restore(&tool, &path, &check).unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), KEY);
}

/// The tool refuses, hangs, is locked out or keeps something else: the file stays, whole, and the key is had from it.
#[test]
fn whatever_the_tool_does_wrong_the_file_stays() {
    for fault in ["answer", "hang", "mangle", "locked"] {
        let bench = Bench::new();
        let mut tool = if fault == "locked" { bench.tool_when(Arc::new(|| false)) } else { bench.tool() };
        tool.deadline = if fault == "hang" { Duration::from_millis(200) } else { tool.deadline };
        fs::write(bench.path(fault), "51").unwrap();
        let path = key_file_in(&bench);
        for _ in 0..2 {
            let loaded = key_file::load(&tool, &path, &check).unwrap().unwrap();
            assert_eq!(loaded.text.expose(), KEY, "{fault}");
            assert!(matches!(loaded.kept, Kept::File(Reason::Refused | Reason::Failed(_))), "{fault}: {:?}", loaded.kept);
            assert_eq!(fs::read_to_string(&path).unwrap(), KEY, "{fault}");
            time_passes(&path);
        }
    }
}
