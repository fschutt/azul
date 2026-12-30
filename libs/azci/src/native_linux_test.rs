//! The native Linux lane: the list, the refusals, the step, the start, the audit.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-native-linux-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    set_mode(&folder, 0o700);
    Scratch::new(folder)
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn sub(base: &Path, name: &str) -> PathBuf {
    let path = base.join(name);
    fs::create_dir_all(&path).unwrap();
    set_mode(&path, 0o700);
    path
}

/// The repository of the jobs in these tests.
static REPO: &str = "octocat/hello";

fn entry(name: &str) -> Entry {
    Entry { repo: REPO.to_string(), name: name.to_string(), path: PathBuf::from(format!("/usr/bin/{name}")), size: 123456, mtime_ns: 1_700_000_000_123_456_789, inode: 99, beside: Vec::new() }
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

// ---------------------------------------------------------------------------------------------
// the words of a step

#[test]
fn a_native_step_is_a_command_that_begins_with_the_mark() {
    assert!(is_step("@linux qemu-system-x86_64 -m 64"));
    assert!(is_step("  @linux\ttrue"));
    assert!(is_step("@linux"));
    assert!(!is_step("@linuxy true"));
    assert!(!is_step("@macos target/t"));
    assert!(!is_step("echo @linux"));
    assert!(!is_step("linux true"));
}

#[test]
fn the_words_of_a_step_are_split_by_blanks_and_quotes_and_taken_as_written() {
    assert_eq!(words("echo a  b").unwrap(), ["echo", "a", "b"]);
    assert_eq!(words("echo 'a  b' \"c d\" e'f'g").unwrap(), ["echo", "a  b", "c d", "efg"]);
    assert_eq!(words("echo '$HOME' '' x").unwrap(), ["echo", "$HOME", "", "x"]);
    assert_eq!(words("a\tb").unwrap(), ["a", "b"]);
    assert_eq!(words("ls * ? ~").unwrap(), ["ls", "*", "?", "~"]);
    assert_eq!(words("   ").unwrap(), Vec::<String>::new());
}

#[test]
fn every_feature_of_a_shell_refuses_the_step_with_a_named_message() {
    for c in ['$', '`', '|', ';', '&', '<', '>', '(', ')', '\\'] {
        let why = words(&format!("echo a{c}b")).unwrap_err();
        assert!(why.contains("starts a feature of a shell"), "{c}: {why}");
    }
    for text in ["echo \"a$b\"", "echo \"a`b`\"", "echo \"a\\b\""] {
        assert!(words(text).unwrap_err().contains("starts a feature of a shell"), "{text}");
    }
    assert_eq!(words("echo 'a$b`c|d;e'").unwrap(), ["echo", "a$b`c|d;e"]);
    assert!(words("echo a\nb").is_err());
    assert!(words("echo a\0b").is_err());
    assert!(words("echo 'a").unwrap_err().contains("quote is not closed"));
    assert!(words("echo \"a").unwrap_err().contains("quote is not closed"));
}

#[test]
fn the_cap_of_a_step_is_a_refusal_with_a_count() {
    let long = format!("echo {}", "a".repeat(MOST_COMMAND));
    assert!(words(&long).unwrap_err().contains("bytes"));
    let many = format!("echo {}", "a ".repeat(MOST_WORDS + 1));
    assert!(words(&many).unwrap_err().contains("words"));
}

#[test]
fn the_flags_of_a_step_come_before_the_program_and_the_words_after_it_are_the_programs_own() {
    let step = Step::parse("@linux --until-line AZCI-KVM-OK --timeout 120 qemu-system-x86_64 -accel kvm -m 64").unwrap();
    assert_eq!(step.until_line.as_deref(), Some("AZCI-KVM-OK"));
    assert_eq!(step.timeout_s, Some(120));
    assert_eq!(step.program, "qemu-system-x86_64");
    assert_eq!(step.args, strings(&["-accel", "kvm", "-m", "64"]));
    let plain = Step::parse("@linux echo --timeout 5").unwrap();
    assert_eq!((plain.until_line, plain.timeout_s, plain.program.as_str()), (None, None, "echo"));
    assert_eq!(plain.args, strings(&["--timeout", "5"]));
    let quoted = Step::parse("@linux --until-line 'boot ok' echo 'a b'").unwrap();
    assert_eq!(quoted.until_line.as_deref(), Some("boot ok"));
    assert_eq!(quoted.args, strings(&["a b"]));
}

#[test]
fn a_step_with_a_missing_program_or_a_path_or_a_bad_flag_is_refused_with_what_to_write() {
    assert!(Step::parse("@linux").unwrap_err().contains("names a program"));
    assert!(Step::parse("@linux --timeout 5").unwrap_err().contains("names a program"));
    assert!(Step::parse("@linux /usr/bin/qemu").unwrap_err().contains("bare name"));
    assert!(Step::parse("@linux ./qemu").unwrap_err().contains("bare name"));
    assert!(Step::parse("@linux --bogus echo").unwrap_err().contains("--until-line TEXT and --timeout N"));
    assert!(Step::parse("@linux --until-line").unwrap_err().contains("--until-line takes"));
    assert!(Step::parse("@linux --until-line '' echo").unwrap_err().contains("--until-line takes"));
    assert!(Step::parse("@linux --timeout 0 echo").unwrap_err().contains("--timeout takes"));
    assert!(Step::parse("@linux --timeout 99999999 echo").unwrap_err().contains("--timeout takes"));
    assert!(Step::parse("@linux --timeout x echo").unwrap_err().contains("--timeout takes"));
    assert!(Step::parse("echo hi").is_err());
    let at_cap = format!("@linux --until-line {} echo", "a".repeat(MOST_PATTERN));
    let over = format!("@linux --until-line {} echo", "a".repeat(MOST_PATTERN + 1));
    assert!(Step::parse(&at_cap).is_ok());
    assert!(Step::parse(&over).unwrap_err().contains("--until-line takes"));
}

/// The shape of a digest of a step: the number of SHA-384 (33, the default hash of ids in azlin-crypto), a dash and 16 hex digits.
fn has_digest_shape(digest: &str) -> bool {
    let prefix = format!("{}-", azul_crypto::ids::SHA384);
    digest.strip_prefix(&prefix).is_some_and(|hex| hex.len() == 16 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

#[test]
fn the_digest_of_a_step_names_the_algorithm_and_hides_the_words() {
    let one = Step::parse("@linux echo a-secret-word").unwrap();
    let two = Step::parse("@linux echo another").unwrap();
    assert!(has_digest_shape(&one.digest()), "{}", one.digest());
    assert_ne!(one.digest(), two.digest());
    assert_eq!(one.digest(), Step::parse("@linux echo a-secret-word").unwrap().digest());
    assert!(!one.digest().contains("secret"));
}

#[test]
fn the_matcher_finds_a_literal_text_and_takes_dots_and_stars_as_letters() {
    let found = |text: &str, pattern: &str| Finder::new(pattern).found_in(text.as_bytes());
    assert!(found("boot\nAZCI-KVM-OK\n", "AZCI-KVM-OK"));
    assert!(!found("boot\nAZCI-KVM-O\n", "AZCI-KVM-OK"));
    assert!(found("aaab", "aab"));
    assert!(found("abcabcabd", "abcabd"));
    assert!(found("x", "x"));
    assert!(!found("", "x"));
    assert!(!found("ab", "abc"));
    // a dot, a star and a bracket are letters
    assert!(found("a.b*c[d]", ".b*c[d]"));
    assert!(!found("axbxc", "a.b"));
}

#[test]
fn the_matcher_takes_linear_time_on_a_line_made_to_slow_a_naive_search() {
    let text = vec![b'a'; MOST_LINE];
    let pattern = format!("{}b", "a".repeat(MOST_PATTERN - 1));
    let began = Instant::now();
    for _ in 0..200 {
        assert!(!Finder::new(&pattern).found_in(&text));
    }
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

// ---------------------------------------------------------------------------------------------
// the refused names

#[test]
fn a_program_that_starts_other_programs_is_refused_by_its_name() {
    for name in [
        "sh", "bash", "dash", "ash", "zsh", "fish", "ksh", "csh", "tcsh", "env", "xargs", "busybox", "python", "python3", "python3.12", "perl", "perl5.38", "ruby", "node", "nodejs", "lua", "lua5.4", "luajit", "php", "php8.2", "awk", "gawk", "mawk", "nawk", "sed", "find", "sudo", "su", "doas", "ssh",
        "nsenter", "chroot", "unshare", "setpriv",
    ] {
        assert!(refused(name), "{name}");
        let why = resolve(name, REPO, &[PathBuf::from("/usr/bin"), PathBuf::from("/bin")], 1000).unwrap_err();
        assert!(why.contains("may not be on the list"), "{name}: {why}");
    }
    for name in ["qemu-system-x86_64", "qemu-img", "kvm", "firecracker", "true", "echo", "cargo", "make", "suspend", "finder"] {
        assert!(!refused(name), "{name}");
    }
}

#[test]
fn a_name_is_a_bare_name_of_a_program() {
    for fine in ["qemu-system-x86_64", "qemu-img", "g++", "a", "x.y_z+1"] {
        assert!(valid_name(fine).is_ok(), "{fine}");
    }
    let long = "a".repeat(65);
    for bad in ["", "-x", ".x", "a b", "a/b", "../x", "a$b", "\u{e9}", long.as_str()] {
        assert!(valid_name(bad).is_err(), "{bad:?}");
    }
    assert!(valid_name("/usr/bin/x").unwrap_err().contains("bare name"));
}

// ---------------------------------------------------------------------------------------------
// the list

#[test]
fn a_line_of_the_list_is_read_back_and_a_bad_line_is_left_out() {
    let one = entry("qemu-system-x86_64");
    assert_eq!(one.to_line(), "linux octocat/hello qemu-system-x86_64 /usr/bin/qemu-system-x86_64 123456 1700000000123456789 99");
    assert_eq!(Entry::parse(&one.to_line()), Some(one));
    // the last one is a line of an azci that let every repository have the program
    for bad in ["", "linux", "linux o/n a /x 1 2", "macos o/n a /x 1 2 3", "linux o/n a x 1 2 3", "linux o/n -a /x 1 2 3", "linux o/n a /x one 2 3", "linux o/n a /x 1 2 3 4", "linux o a /x 1 2 3", "linux o/n/m a /x 1 2 3", "linux a /x 1 2 3"] {
        assert_eq!(Entry::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn the_list_keeps_the_mac_lines_first_and_the_linux_lines_after_them() {
    let list = List { macos: Some(Allowed { busy_load: 1.5, free_memory: 5 }), linux: vec![entry("qemu-img"), entry("qemu-system-x86_64")], ..List::default() };
    let text = list.to_text();
    assert!(text.starts_with("macos\n"), "{text}");
    assert_eq!(List::parse(&text), list);
    // the old file of the Mac lane is a list of Mac lines only
    let old = List::parse("macos\nbusy-load=1.5\nfree-memory=5\n");
    assert_eq!(old.macos, Some(Allowed { busy_load: 1.5, free_memory: 5 }));
    assert!(old.linux.is_empty());
    // with the Mac lane off the file begins with a Linux line, and the Mac lane reads it as empty
    let only = List { macos: None, linux: vec![entry("qemu-img")], ..List::default() };
    assert!(only.to_text().starts_with("linux "));
    assert_eq!(Allowed::parse(&only.to_text()), None);
    assert_eq!(List::parse(&only.to_text()), only);
    assert_eq!(List::parse(""), List::default());
}

#[test]
fn a_program_twice_in_the_file_counts_once_and_the_later_line_wins() {
    let mut later = entry("qemu-img");
    later.size = 7;
    let text = format!("{}\n{}\n", entry("qemu-img").to_line(), later.to_line());
    let list = List::parse(&text);
    assert_eq!(list.linux, vec![later]);
}

#[test]
fn the_text_of_the_list_says_the_rule_and_the_line_to_type() {
    let text = list_text(&List { macos: None, linux: vec![entry("qemu-img")], ..List::default() }, None);
    assert!(text.contains(SENTENCE), "{text}");
    assert!(text.contains("azci native allow linux PROGRAM --repo OWNER/NAME"), "{text}");
    assert!(text.contains("qemu-img for octocat/hello is /usr/bin/qemu-img (123456 bytes)"), "{text}");
    let refused = list_text(&List::default(), Some("the file has mode 0660"));
    assert!(refused.contains("counts as empty: the file has mode 0660"), "{refused}");
}

#[test]
fn a_list_with_bits_of_group_or_others_counts_as_empty_and_the_message_has_the_chmod_line() {
    let base = folder("list-mode");
    let list = List { macos: None, linux: vec![entry("qemu-img")], ..List::default() };
    write(&base, &list).unwrap();
    let file = list_path(&base);
    assert_eq!(mode_of(&file), 0o600);
    assert_eq!(read(&base), (list.clone(), None));
    for mode in [0o660, 0o640, 0o644, 0o666, 0o604] {
        set_mode(&file, mode);
        let (found, why) = read(&base);
        assert_eq!(found, List::default(), "{mode:o}");
        let why = why.unwrap();
        assert!(why.starts_with(&format!("{}: the file has mode {mode:04o}", file.display())), "{why}");
        assert!(why.ends_with(&format!("chmod 600 {}", file.display())), "{why}");
        assert_eq!(private::check_files(&files_of(&base)).unwrap_err(), why);
    }
    set_mode(&file, 0o600);
    assert_eq!(read(&base).0, list);
}

#[test]
fn a_link_or_a_folder_in_place_of_the_list_counts_as_empty_with_a_reason() {
    let base = folder("list-link");
    let real = base.join("elsewhere");
    fs::write(&real, entry("qemu-img").to_line()).unwrap();
    set_mode(&real, 0o600);
    std::os::unix::fs::symlink(&real, list_path(&base)).unwrap();
    let (found, why) = read(&base);
    assert_eq!(found, List::default());
    assert!(why.unwrap().contains("a link stands where the file belongs"));
    fs::remove_file(list_path(&base)).unwrap();
    fs::create_dir(list_path(&base)).unwrap();
    let (found, why) = read(&base);
    assert_eq!(found, List::default());
    assert!(why.unwrap().contains("not a regular file"));
}

#[test]
fn a_missing_list_is_an_empty_list_and_passes_the_start_check() {
    let base = folder("list-missing");
    assert_eq!(read(&base), (List::default(), None));
    assert!(private::check_files(&files_of(&base)).is_ok());
}

#[test]
fn writing_the_list_makes_a_file_with_mode_0600_and_replaces_a_link_by_a_file() {
    let base = folder("list-write");
    let elsewhere = base.join("elsewhere");
    fs::write(&elsewhere, "kept").unwrap();
    std::os::unix::fs::symlink(&elsewhere, list_path(&base)).unwrap();
    write(&base, &List { macos: None, linux: vec![entry("qemu-img")], ..List::default() }).unwrap();
    assert_eq!(mode_of(&list_path(&base)), 0o600);
    assert!(!fs::symlink_metadata(list_path(&base)).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "kept");
    let parts: Vec<_> = fs::read_dir(&base).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).collect();
    assert!(parts.is_empty());
}

// ---------------------------------------------------------------------------------------------
// putting a program on the list

#[cfg(target_os = "linux")]
fn copy_of(from: &str, to: &Path) {
    let source = ["/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(from)).find(|p| p.is_file()).expect("a program of the system");
    fs::copy(source, to).unwrap();
    set_mode(to, 0o755);
}

#[test]
fn a_program_is_looked_for_in_the_folders_in_their_order_and_its_file_is_noted() {
    let base = folder("resolve-order");
    let (first, second) = (sub(&base, "first"), sub(&base, "second"));
    fs::write(second.join("tool"), "second").unwrap();
    set_mode(&second.join("tool"), 0o755);
    let me = current_uid();
    let found = resolve("tool", REPO, &[first.clone(), second.clone()], me).unwrap();
    assert_eq!(found.path, second.join("tool").canonicalize().unwrap());
    assert_eq!((found.size, found.name.as_str()), (6, "tool"));
    fs::write(first.join("tool"), "the first").unwrap();
    set_mode(&first.join("tool"), 0o755);
    let found = resolve("tool", REPO, &[first.clone(), second], me).unwrap();
    assert_eq!(found.path, first.join("tool").canonicalize().unwrap());
    assert_eq!(found.size, 9);
    let why = resolve("missing", REPO, &[first], me).unwrap_err();
    assert!(why.starts_with("missing: no such program in "), "{why}");
}

#[test]
fn a_program_is_looked_for_in_the_three_fixed_folders_only() {
    let base = folder("resolve-path");
    let elsewhere = sub(&base, "elsewhere");
    fs::write(elsewhere.join("only-here"), "x").unwrap();
    set_mode(&elsewhere.join("only-here"), 0o755);
    let fixed: Vec<PathBuf> = FOLDERS.iter().map(PathBuf::from).collect();
    assert!(resolve("only-here", REPO, &fixed, current_uid()).is_err());
    assert_eq!(FOLDERS, ["/usr/local/bin", "/usr/bin", "/bin"]);
}

#[test]
fn a_link_that_leads_to_a_refused_program_is_refused_by_the_name_of_the_file() {
    let base = folder("resolve-link");
    let bin = sub(&base, "bin");
    fs::write(bin.join("busybox"), "x").unwrap();
    set_mode(&bin.join("busybox"), 0o755);
    std::os::unix::fs::symlink(bin.join("busybox"), bin.join("qemu-fake")).unwrap();
    let why = resolve("qemu-fake", REPO, &[bin], current_uid()).unwrap_err();
    assert!(why.contains("qemu-fake leads to busybox") && why.contains("may not be on the list"), "{why}");
}

#[test]
fn a_file_with_the_setuid_or_setgid_bit_is_refused() {
    let base = folder("resolve-setuid");
    let bin = sub(&base, "bin");
    for (name, mode) in [("with-setuid", 0o4755), ("with-setgid", 0o2755)] {
        fs::write(bin.join(name), "x").unwrap();
        set_mode(&bin.join(name), mode);
        let why = resolve(name, REPO, &[bin.clone()], current_uid()).unwrap_err();
        assert!(why.contains("setuid or the setgid bit"), "{name}: {why}");
    }
}

#[test]
fn a_file_writable_by_all_or_missing_the_run_bit_or_of_another_kind_is_refused() {
    let base = folder("resolve-file");
    let bin = sub(&base, "bin");
    fs::write(bin.join("writable"), "x").unwrap();
    set_mode(&bin.join("writable"), 0o757);
    fs::write(bin.join("plain"), "x").unwrap();
    set_mode(&bin.join("plain"), 0o644);
    fs::create_dir(bin.join("a-folder")).unwrap();
    let me = current_uid();
    assert!(resolve("writable", REPO, &[bin.clone()], me).unwrap_err().contains("every account can write in the file"));
    assert!(resolve("plain", REPO, &[bin.clone()], me).unwrap_err().contains("cannot be run"));
    assert!(resolve("a-folder", REPO, &[bin], me).unwrap_err().contains("not a regular file"));
}

#[test]
fn a_folder_that_every_account_can_write_in_is_refused() {
    let base = folder("resolve-folder");
    let bin = sub(&base, "bin");
    fs::write(bin.join("tool"), "x").unwrap();
    set_mode(&bin.join("tool"), 0o755);
    set_mode(&bin, 0o777);
    let why = resolve("tool", REPO, &[bin.clone()], current_uid()).unwrap_err();
    assert!(why.contains("every account can write in this folder") && why.starts_with(&bin.canonicalize().unwrap().display().to_string()), "{why}");
    set_mode(&bin, 0o700);
    assert!(resolve("tool", REPO, &[bin], current_uid()).is_ok());
}

#[test]
fn a_file_of_an_account_besides_root_and_the_user_is_refused() {
    let base = folder("resolve-owner");
    let bin = sub(&base, "bin");
    fs::write(bin.join("tool"), "x").unwrap();
    set_mode(&bin.join("tool"), 0o755);
    // the user of azci is another account than the owner of the file
    let why = resolve("tool", REPO, &[bin], current_uid() + 1).unwrap_err();
    assert!(why.contains("belongs to user id") && why.contains("neither root nor the user of azci"), "{why}");
}

// ---------------------------------------------------------------------------------------------
// the files of the node's own list

#[test]
fn the_list_is_read_again_every_time_so_an_entry_put_in_by_hand_for_a_refused_name_is_refused() {
    let base = folder("hand-edit");
    let root = sub(&base, "store");
    let place = place_at(root.clone(), &["/usr/bin"]);
    let line = Entry { repo: REPO.to_string(), name: "sh".to_string(), path: PathBuf::from("/usr/bin/dash"), size: 1, mtime_ns: 1, inode: 1, beside: Vec::new() };
    write(&root, &List { macos: None, linux: vec![line], ..List::default() }).unwrap();
    let why = place.allowed(&Step::parse("@linux sh -c x").unwrap(), Some(REPO)).unwrap_err();
    assert!(why.contains("may not be on the list"), "{why}");
}

#[test]
fn a_program_off_the_list_is_refused_with_the_exact_line_to_type() {
    let base = folder("not-listed");
    let place = place_at(sub(&base, "store"), &["/usr/bin"]);
    let why = place.allowed(&Step::parse("@linux qemu-system-x86_64 -accel kvm").unwrap(), Some(REPO)).unwrap_err();
    assert!(why.contains("qemu-system-x86_64 is not on the list of native programs of this node"), "{why}");
    assert!(why.ends_with("On the node, run: azci native allow linux qemu-system-x86_64 --repo octocat/hello"), "{why}");
    // the program that one repository may start is none for another one, and none for a job whose repository this node does not know
    write(&place.root, &List { macos: None, linux: vec![entry("qemu-system-x86_64")], ..List::default() }).unwrap();
    let step = Step::parse("@linux qemu-system-x86_64").unwrap();
    let why = place.allowed(&step, Some("octocat/other")).unwrap_err();
    assert!(why.contains("is not on the list of native programs of this node for octocat/other"), "{why}");
    let why = place.allowed(&step, None).unwrap_err();
    assert!(why.contains("the repository of this job is not known here"), "{why}");
    // a list that is refused says why
    write(&place.root, &List { macos: None, linux: vec![entry("qemu-system-x86_64")], ..List::default() }).unwrap();
    set_mode(&list_path(&place.root), 0o660);
    let why = place.allowed(&Step::parse("@linux qemu-system-x86_64").unwrap(), Some(REPO)).unwrap_err();
    assert!(why.contains("the file has mode 0660") && why.contains("azci native allow linux qemu-system-x86_64"), "{why}");
}

#[test]
fn a_node_that_runs_as_root_refuses_a_native_step() {
    let base = folder("root");
    let place = Place { me: 0, ..place_at(sub(&base, "store"), &["/usr/bin"]) };
    write(&place.root, &List { macos: None, linux: vec![entry("qemu-img")], ..List::default() }).unwrap();
    let why = place.allowed(&Step::parse("@linux qemu-img info x").unwrap(), Some(REPO)).unwrap_err();
    assert!(why.contains("does not start as root"), "{why}");
}

#[test]
fn a_native_step_passes_the_kvm_refusal_of_wasm_jobs_and_another_command_meets_it() {
    let probe = || crate::kvm::Probe { device: false, opens: None, cpu: None, hypervisor: None, in_group: None, usable: false, why: "no device".to_string() };
    assert_eq!(crate::kvm::refusal("@linux qemu-system-x86_64 -enable-kvm", || panic!("a native step asked the probe")), None);
    assert!(crate::kvm::refusal("qemu-system-x86_64 -enable-kvm", probe).is_some());
    let run = crate::parse_run(&strings(&["--", "@linux qemu-system-x86_64 -enable-kvm -m 64"]));
    assert!(run.is_ok(), "{:?}", run.err());
}

// ---------------------------------------------------------------------------------------------
// running a step (programs of the system, run from /usr/bin and /bin as they are)

/// The step of a test beside the test: the program with its words, in the files of the job, with the environment that a box gives it too.
pub(super) fn command_of(place: &Place, step: &Step, entry: &Entry, run: &Run) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    let path: Vec<String> = place.folders.iter().map(|folder| folder.display().to_string()).collect();
    let mut command = std::process::Command::new(&entry.path);
    command.arg0(&entry.name).args(&step.args).current_dir(run.work).env_clear().stdin(std::process::Stdio::null());
    command.env("PATH", path.join(":")).env("HOME", run.job).env("TMPDIR", run.job).env("LANG", "C.UTF-8").env("TERM", "dumb");
    command
}

/// Runs the step of a test, and tells its end the way a box does.
pub(super) fn beside_the_test(step: own_box::Step, limit: Duration, stop: &dyn Fn() -> bool) -> BoxEnd {
    use crate::{own_end::{NoAnswer, NotStarted}, system::Ended};
    let ended = step.asked().and_then(|mut command| crate::system::run_watched(&mut command, limit, Duration::from_millis(200), &mut |_| {}, stop).map_err(|e| e.to_string()));
    match ended {
        Err(why) => BoxEnd::NotStarted(NotStarted::NotAsked(why)),
        Ok(Ended::Code(code)) => u8::try_from(code).ok().and_then(std::num::NonZeroU8::new).map_or(BoxEnd::Passed, BoxEnd::Code),
        Ok(Ended::Limit) if stop() => BoxEnd::Cancelled,
        Ok(Ended::Limit) => BoxEnd::Limit(Limit::StepTime { seconds: limit.as_secs() }),
        Ok(Ended::Signal(signal)) => BoxEnd::Signal(signal),
        Ok(Ended::Unknown) => BoxEnd::NoAnswer(NoAnswer::NotKnown),
    }
}

/// The node of the store at `root`, which looks for programs in `folders`.
fn place_at(root: PathBuf, folders: &[&str]) -> Place {
    Place { root, folders: folders.iter().map(PathBuf::from).collect(), me: current_uid(), walls: Walls::OfATest, machine: crate::processor::Machine::here() }
}

/// The supervisor of a job on such a node.
#[cfg(target_os = "linux")]
fn supervise(store: &Store, job: &Job) -> Done {
    supervise_in(&place_at(store.root.clone(), &FOLDERS), store, job, &[])
}

#[cfg(target_os = "linux")]
struct Scene {
    place: Place,
    work: PathBuf,
    /// The folder of the job.
    job: PathBuf,
    log: PathBuf,
    _base: Scratch,
}

#[cfg(target_os = "linux")]
fn scene(name: &str) -> Scene {
    let base = folder(name);
    let place = place_at(sub(&base, "store"), &["/usr/bin", "/bin"]);
    let (work, job, log) = (sub(&base, "work"), sub(&base, "job"), base.join("log"));
    fs::write(&log, "").unwrap();
    Scene { place, work, job, log, _base: base }
}

#[cfg(target_os = "linux")]
impl Scene {
    fn allow(&self, name: &str) -> Entry {
        let found = resolve(name, REPO, &self.place.folders, self.place.me).unwrap();
        let (mut list, why) = read(&self.place.root);
        assert_eq!(why, None);
        list.allow(found.clone());
        write(&self.place.root, &list).unwrap();
        found
    }

    fn go_with(&self, command: &str, hidden: &[String], cancel: &dyn Fn() -> bool) -> Result<Done, String> {
        let step = Step::parse(command).unwrap();
        let entry = self.place.allowed(&step, Some(REPO))?;
        let run = Run { code: "abc-defg-hij".to_string(), job: &self.job, work: &self.work, log: &self.log, hidden, requester: "local" };
        self.place.run(&step, &entry, &run, cancel)
    }

    fn go(&self, command: &str) -> Done {
        self.go_with(command, &[], &|| false).unwrap()
    }

    fn log(&self) -> String {
        String::from_utf8_lossy(&fs::read(&self.log).unwrap_or_default()).into_owned()
    }

    fn audit(&self) -> String {
        fs::read_to_string(self.place.root.join(AUDIT)).unwrap_or_default()
    }
}

/// Whether a process of the system has `needle` in its command line.
#[cfg(target_os = "linux")]
fn running(needle: &str) -> bool {
    fs::read_dir("/proc").unwrap().flatten().any(|entry| {
        entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) && fs::read(entry.path().join("cmdline")).is_ok_and(|line| String::from_utf8_lossy(&line).contains(needle))
    })
}

/// Waits a few seconds for a process to be gone (the system takes a moment to remove what was killed).
#[cfg(target_os = "linux")]
fn gone(needle: &str) -> bool {
    for _ in 0..150 {
        if !running(needle) {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

#[cfg(target_os = "linux")]
#[test]
fn a_step_runs_the_listed_program_with_its_words_as_the_argv_and_the_words_stay_literal() {
    let scene = scene("argv");
    scene.allow("echo");
    let done = scene.go("@linux echo 'a  b' \"c d\" '$HOME' *");
    assert_eq!((done.status, done.exit), (Status::Passed, Some(0)), "{}", scene.log());
    assert!(scene.log().contains("a  b c d $HOME *\n"), "{}", scene.log());
    assert!(scene.log().contains("azci: native step: echo is "), "{}", scene.log());
    assert!(scene.log().contains("asked by local"), "{}", scene.log());
}

#[cfg(target_os = "linux")]
#[test]
fn the_environment_is_cleaned_and_a_variable_of_the_parent_stays_with_the_parent() {
    // cargo gives every test process this variable, so the parent has it
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let scene = scene("env");
    scene.allow("printenv");
    let done = scene.go("@linux printenv");
    assert_eq!(done.status, Status::Passed, "{}", scene.log());
    let log = scene.log();
    assert!(!log.contains("CARGO_MANIFEST_DIR"), "{log}");
    let mut names: Vec<&str> = log.lines().filter(|l| !l.starts_with("azci: ")).filter_map(|l| l.split_once('=').map(|(n, _)| n)).collect();
    names.sort();
    assert_eq!(names, ["HOME", "LANG", "PATH", "TERM", "TMPDIR"], "{log}");
    assert!(log.contains("PATH=/usr/bin:/bin\n"), "{log}");
    assert!(log.contains(&format!("HOME={}\n", scene.job.display())) && log.contains(&format!("TMPDIR={}\n", scene.job.display())), "{log}");
    assert!(log.contains("LANG=C.UTF-8\n") && log.contains("TERM=dumb\n"), "{log}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_step_runs_in_the_work_folder_of_the_job() {
    let scene = scene("cwd");
    scene.allow("pwd");
    let done = scene.go("@linux pwd");
    assert_eq!(done.status, Status::Passed, "{}", scene.log());
    assert!(scene.log().contains(&format!("{}\n", scene.work.canonicalize().unwrap().display())), "{}", scene.log());
}

#[cfg(target_os = "linux")]
#[test]
fn the_exit_code_of_the_program_is_the_exit_code_of_the_step() {
    let scene = scene("exit");
    scene.allow("true");
    scene.allow("false");
    let ok = scene.go("@linux true");
    assert_eq!((ok.status, ok.exit, ok.signal), (Status::Passed, Some(0), None));
    let bad = scene.go("@linux false");
    assert_eq!((bad.status, bad.exit), (Status::Failed, Some(1)), "{}", bad.why);
    assert!(bad.why.contains("exit 1"), "{}", bad.why);
}

#[cfg(target_os = "linux")]
#[test]
fn the_limit_ends_the_program_with_all_that_it_started() {
    let scene = scene("limit");
    scene.allow("timeout");
    let began = Instant::now();
    let done = scene.go("@linux --timeout 1 timeout 120 sleep 97.31");
    assert_eq!((done.status, done.exit), (Status::Failed, Some(124)), "{}", scene.log());
    assert!(done.why.contains("step limit of 1 s"), "{}", done.why);
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    assert!(gone("97.31"), "the sleep that timeout started is still there");
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_exits_on_its_own_takes_what_it_started_with_it() {
    let mut scene = scene("exited-leader");
    let bin = sub(scene.job.parent().unwrap(), "bin");
    fs::write(bin.join("launcher"), "#!/bin/sh\n/bin/sleep 97.33 &\nexit 0\n").unwrap();
    set_mode(&bin.join("launcher"), 0o755);
    scene.place.folders = vec![bin];
    scene.allow("launcher");
    let began = Instant::now();
    let done = scene.go("@linux launcher");
    assert_eq!((done.status, done.exit), (Status::Passed, Some(0)), "{}", scene.log());
    assert!(began.elapsed() < Duration::from_secs(30), "{:?}", began.elapsed());
    assert!(gone("97.33"), "the sleep that the launcher started is still there");
}

#[cfg(target_os = "linux")]
#[test]
fn the_line_the_step_waits_for_passes_the_step_and_ends_the_program() {
    let scene = scene("until");
    scene.allow("yes");
    let word = format!("AZCI-KVM-OK-{}", std::process::id());
    let began = Instant::now();
    let done = scene.go(&format!("@linux --until-line {word} --timeout 60 yes {word}"));
    assert_eq!((done.status, done.exit), (Status::Passed, Some(0)), "{}", done.why);
    assert!(done.why.contains("showed") && done.why.contains("the program was ended"), "{}", done.why);
    assert!(began.elapsed() < Duration::from_secs(30), "{:?}", began.elapsed());
    assert!(gone(&format!("yes\0{word}")), "yes is still running");
    assert!(scene.log().len() < 64 << 20, "the log of a step that was ended at its line holds {} bytes", scene.log().len());
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_ends_before_the_line_shows_fails_the_step() {
    let scene = scene("early");
    scene.allow("echo");
    let done = scene.go("@linux --until-line never-printed echo hello");
    assert_eq!(done.status, Status::Failed);
    assert_eq!(done.exit, Some(1));
    assert!(done.why.contains("before a line with \"never-printed\" showed"), "{}", done.why);
    let found = scene.go("@linux --until-line ell echo hello");
    assert_eq!((found.status, found.exit), (Status::Passed, Some(0)), "{}", found.why);
}

#[cfg(target_os = "linux")]
#[test]
fn a_request_to_cancel_ends_the_step_and_its_program() {
    let scene = scene("cancel");
    scene.allow("sleep");
    let asked = Arc::new(AtomicBool::new(false));
    let later = asked.clone();
    let helper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        later.store(true, Ordering::Relaxed);
    });
    let done = scene.go_with("@linux sleep 97.32", &[], &|| asked.load(Ordering::Relaxed)).unwrap();
    helper.join().unwrap();
    assert_eq!((done.status, done.exit), (Status::Cancelled, None));
    assert!(gone("97.32"), "the sleep is still there");
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_changed_since_it_was_allowed_is_refused_before_it_starts() {
    let base = folder("changed");
    let bin = sub(&base, "bin");
    copy_of("true", &bin.join("true"));
    let place = Place { root: sub(&base, "store"), folders: vec![bin.clone()], ..place_at(PathBuf::new(), &[]) };
    let found = resolve("true", REPO, &place.folders, place.me).unwrap();
    write(&place.root, &List { macos: None, linux: vec![found], ..List::default() }).unwrap();
    let log = base.join("log");
    fs::write(&log, "").unwrap();
    let (work, job) = (sub(&base, "work"), sub(&base, "job"));
    let step = Step::parse("@linux true").unwrap();
    let ask = |place: &Place| -> Result<Done, String> {
        let entry = place.allowed(&step, Some(REPO))?;
        place.run(&step, &entry, &Run { code: "abc-defg-hij".to_string(), job: &job, work: &work, log: &log, hidden: &[], requester: "local" }, &|| false)
    };
    // the same file in place: a longer file
    let mut bytes = fs::read(bin.join("true")).unwrap();
    bytes.push(0);
    fs::write(bin.join("true"), &bytes).unwrap();
    let why = ask(&place).unwrap_err();
    assert!(why.contains("true changed since it was allowed: azci native allow linux true --repo octocat/hello"), "{why}");
    // another file of the same size in its place: another inode
    copy_of("true", &bin.join("true.new"));
    let again = resolve("true", REPO, &place.folders, place.me).unwrap();
    write(&place.root, &List { macos: None, linux: vec![again], ..List::default() }).unwrap();
    fs::rename(bin.join("true.new"), bin.join("true")).unwrap();
    let why = ask(&place).unwrap_err();
    assert!(why.contains("changed since it was allowed"), "{why}");
    assert_eq!(scene_log(&log), "", "the step left the log empty");
}

#[cfg(target_os = "linux")]
#[test]
fn what_the_program_printed_is_told_apart_from_the_remarks_of_azci_around_it() {
    let scene = scene("printed");
    scene.allow("ls");
    let done = scene.go("@linux ls no-such-file");
    assert_eq!(done.status, Status::Failed, "{}", scene.log());
    let log = scene.log();
    assert!(log.starts_with("azci: ") && log.contains("azci: native step ended: "), "{log}");
    let part = done.printed.within(log.len() as u64);
    let own = &log[part.start as usize..part.end as usize];
    assert!(own.contains("no-such-file") && !own.contains("azci"), "{own}\n---\n{log}");
    assert_eq!(crate::stepwise::tail_in(&scene.log, &done.printed), [own.trim_end()], "one line of ls");
}

#[test]
fn the_end_of_the_box_decides_how_the_step_ended_and_a_line_that_showed_counts_unless_the_memory_ran_out() {
    let plain = Step::parse("@linux true").unwrap();
    let waits = Step::parse("@linux --until-line ready true").unwrap();
    let judged = |step: &Step, ended: BoxEnd, seen: bool| judge(step, &ended, seen, Duration::from_secs(7), 5);
    let short = |done: Done| (done.status, done.exit, done.signal);
    let time = || BoxEnd::Limit(Limit::StepTime { seconds: 7 });
    let code = || BoxEnd::Code(std::num::NonZeroU8::new(3).unwrap());
    assert_eq!(short(judged(&plain, BoxEnd::Passed, false)), (Status::Passed, Some(0), None));
    assert_eq!(short(judged(&plain, code(), false)), (Status::Failed, Some(3), None));
    assert_eq!(short(judged(&plain, BoxEnd::Signal(11), false)), (Status::Failed, None, Some(11)));
    assert_eq!(short(judged(&plain, time(), false)), (Status::Failed, Some(crate::system::LIMIT_EXIT), None));
    assert_eq!(short(judged(&plain, BoxEnd::Cancelled, false)), (Status::Cancelled, None, None));
    // a step that waits for a line passes with the line, however its program ends after it
    for ended in [BoxEnd::Passed, code(), time(), BoxEnd::Cancelled] {
        assert_eq!(short(judged(&waits, ended.clone(), true)), (Status::Passed, Some(0), None), "{ended:?}");
    }
    assert_eq!(short(judged(&waits, BoxEnd::Passed, false)), (Status::Failed, Some(1), None));
    // the kernel ended a process of the step: whatever it says, it has failed for that reason
    for (step, seen) in [(&plain, false), (&waits, true)] {
        let done = judged(step, BoxEnd::Limit(Limit::Memory { megabytes: 4096 }), seen);
        assert_eq!((done.status, done.exit, done.full), (Status::Failed, None, Some(Full::Memory(4096))));
        assert_eq!(done.why, Full::Memory(4096).text());
    }
    // the job was too long, and the program that nobody has an answer of
    assert_eq!(judged(&plain, BoxEnd::Limit(Limit::JobTime { minutes: 60 }), false).status, Status::Failed);
    assert_eq!(judged(&plain, BoxEnd::NoAnswer(crate::own_end::NoAnswer::NotKnown), false).status, Status::Failed);
}

// ---------------------------------------------------------------------------------------------
// what a program has beside the files of the job

#[test]
fn a_program_has_what_the_line_names_and_a_word_that_names_no_such_thing_is_refused() {
    let words = |text: &str| Beside::parse(text).map(|one| one.text());
    for good in ["kvm", "host=static.crates.io", "host=*.crates.io", "memory=8192", "minutes=120"] {
        assert_eq!(words(good), Ok(good.to_string()));
    }
    assert_eq!(words("host=Static.Crates.IO"), Ok("host=static.crates.io".to_string()), "one name for one host");
    for bad in ["", "all", "KVM", "network", "host", "host=", "host=*", "host=localhost", "host=10.0.0.1", "host=a b.example", "memory", "memory=", "memory=0", "memory=lots", "memory=1 disk=2", "memory=1,disk=2", "secrets=1"] {
        assert!(words(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_line_keeps_what_the_program_has_and_a_line_with_an_unknown_word_is_left_out() {
    let mut one = entry("cargo");
    one.beside = vec![Beside::Kvm, Beside::Host("static.crates.io".to_string()), Beside::Size("memory=8192".to_string())];
    let line = one.to_line();
    assert!(line.ends_with(" 99 kvm host=static.crates.io memory=8192"), "{line}");
    assert_eq!(Entry::parse(&line), Some(one.clone()));
    assert_eq!(Entry::parse(&format!("{line} everything")), None);
    assert_eq!(allow_line_again(&one), "azci native allow linux cargo --repo octocat/hello --with kvm --with host=static.crates.io --with memory=8192");
    let text = list_text(&List { macos: None, linux: vec![one], ..List::default() }, None);
    assert!(text.contains("bytes), with kvm, with host=static.crates.io, with memory=8192"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_guest_system_without_the_device_that_it_asks_for_gets_the_line_to_type() {
    let mut scene = scene("asks-for-kvm");
    let bin = sub(&scene.job, "bin");
    fs::write(bin.join("qemu-system-x86_64"), "#!/bin/sh\nexit 0\n").unwrap();
    set_mode(&bin.join("qemu-system-x86_64"), 0o755);
    scene.place.folders = vec![bin];
    let mut found = scene.allow("qemu-system-x86_64");
    let hint = "azci native allow linux qemu-system-x86_64 --repo octocat/hello --with kvm";
    scene.go("@linux qemu-system-x86_64 -enable-kvm -m 64");
    assert!(scene.log().contains(hint), "{}", scene.log());
    // with the device, and for a guest that does not ask for it, the log has no such line
    fs::write(&scene.log, "").unwrap();
    scene.go("@linux qemu-system-x86_64 -m 64");
    found.beside = vec![Beside::Kvm];
    write(&scene.place.root, &List { macos: None, linux: vec![found], ..List::default() }).unwrap();
    scene.go("@linux qemu-system-x86_64 -enable-kvm -m 64");
    assert!(!scene.log().contains("--with kvm"), "{}", scene.log());
}

#[cfg(target_os = "linux")]
fn scene_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

#[cfg(target_os = "linux")]
#[test]
fn every_start_has_a_line_in_the_audit_with_the_digest_in_place_of_the_words() {
    let scene = scene("audit");
    scene.allow("echo");
    scene.go("@linux echo hello-secret-word");
    let audit = scene.audit();
    let lines: Vec<&str> = audit.lines().collect();
    assert_eq!(lines.len(), 2, "{audit}");
    for needle in ["event=exec", "program=echo", "job=abc-defg-hij", "requester=local", "size="] {
        assert!(lines[0].contains(needle), "{needle}: {}", lines[0]);
    }
    let argv = lines[0].split(' ').find_map(|field| field.strip_prefix("argv=")).unwrap_or("");
    assert!(has_digest_shape(argv), "{}", lines[0]);
    assert!(lines[1].contains("event=done") && lines[1].contains("exit=0") && lines[1].contains("ms="), "{}", lines[1]);
    assert!(!audit.contains("hello-secret-word"), "{audit}");
    assert_eq!(mode_of(&scene.place.root.join(AUDIT)), 0o600);
    assert!(private::check_files(&files_of(&scene.place.root)).is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn an_audit_line_that_fails_to_write_refuses_the_start() {
    let scene = scene("audit-refused");
    scene.allow("echo");
    fs::create_dir(scene.place.root.join(AUDIT)).unwrap();
    let why = scene.go_with("@linux echo must-not-run", &[], &|| false).unwrap_err();
    assert!(why.contains("its audit line cannot be written"), "{why}");
    assert!(!scene.log().contains("must-not-run"), "{}", scene.log());
    // an audit file with the mode of a file that others read is refused too
    fs::remove_dir(scene.place.root.join(AUDIT)).unwrap();
    fs::write(scene.place.root.join(AUDIT), "").unwrap();
    set_mode(&scene.place.root.join(AUDIT), 0o666);
    let why = scene.go_with("@linux echo must-not-run", &[], &|| false).unwrap_err();
    assert!(why.contains("chmod 600"), "{why}");
    assert!(!scene.log().contains("must-not-run"), "{}", scene.log());
}

#[cfg(target_os = "linux")]
#[test]
fn the_audit_moves_to_the_old_name_at_the_cap_and_the_log_of_the_job_says_so() {
    let scene = scene("audit-rotate");
    scene.allow("true");
    private::write(&scene.place.root.join(AUDIT), "x".repeat(MOST_AUDIT as usize)).unwrap();
    let done = scene.go("@linux true");
    assert_eq!(done.status, Status::Passed, "{}", scene.log());
    assert!(scene.log().contains("azci: native-audit rotated"), "{}", scene.log());
    let old = scene.place.root.join(AUDIT_OLD);
    assert!(fs::metadata(&old).unwrap().len() >= MOST_AUDIT);
    assert_eq!(mode_of(&old), 0o600);
    assert_eq!(scene.audit().lines().count(), 2, "{}", scene.audit());
}

#[test]
fn starts_that_audit_together_leave_one_whole_line_each() {
    let keep1 = folder("audit-together");
    let root = sub(&keep1, "store");
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let root = root.clone();
            thread::spawn(move || {
                let place = place_at(root, &[]);
                for i in 0..100 {
                    place.audit(&format!("line-{t}-{i}"), &mut Vec::new()).unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let text = fs::read_to_string(root.join(AUDIT)).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 800, "{} bytes", text.len());
    let whole = |line: &&str| line.strip_prefix("line-").and_then(|rest| rest.split_once('-')).is_some_and(|(t, i)| t.parse::<u32>().is_ok() && i.parse::<u32>().is_ok());
    assert!(lines.iter().all(whole), "a line is cut or joined");
}

#[test]
fn a_rotation_that_another_start_did_first_counts_as_done() {
    let keep2 = folder("audit-moved");
    let place = place_at(sub(&keep2, "store"), &[]);
    let mut said = Vec::new();
    assert_eq!(place.rotate_audit(&mut said), Ok(()));
    assert!(said.is_empty(), "{said:?}");
    private::write(&place.root.join(AUDIT), "x").unwrap();
    assert_eq!(place.rotate_audit(&mut said), Ok(()));
    assert_eq!(said, ["native-audit rotated"]);
    assert!(place.root.join(AUDIT_OLD).exists());
}

#[cfg(target_os = "linux")]
#[test]
fn the_values_of_the_secrets_of_the_job_are_masked_in_the_log() {
    let scene = scene("mask");
    scene.allow("echo");
    let done = scene.go_with("@linux echo token s3cret-value end", &strings(&["s3cret-value"]), &|| false).unwrap();
    assert_eq!(done.status, Status::Passed);
    assert!(scene.log().contains("token *** end"), "{}", scene.log());
    assert!(!scene.log().contains("s3cret-value"), "{}", scene.log());
}

#[cfg(target_os = "linux")]
#[test]
fn a_line_over_the_cap_is_matched_in_pieces_and_the_log_says_so() {
    let scene = scene("long-line");
    scene.allow("head");
    let done = scene.go(&format!("@linux head -c {} /dev/zero", MOST_LINE + 1000));
    assert_eq!(done.status, Status::Passed, "{}", done.why);
    let log = scene.log();
    assert!(log.contains(&format!("a line of the output was over {MOST_LINE} bytes")), "{} bytes of log", log.len());
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_fails_to_start_ends_the_step_with_its_name() {
    let base = folder("no-start");
    let bin = sub(&base, "bin");
    // a file that the kernel refuses to execute
    fs::write(bin.join("broken"), [0x7f, b'E', b'L', b'F', 0, 0, 0, 0]).unwrap();
    set_mode(&bin.join("broken"), 0o755);
    let place = Place { root: sub(&base, "store"), folders: vec![bin], ..place_at(PathBuf::new(), &[]) };
    let found = resolve("broken", REPO, &place.folders, place.me).unwrap();
    write(&place.root, &List { macos: None, linux: vec![found], ..List::default() }).unwrap();
    let log = base.join("log");
    fs::write(&log, "").unwrap();
    let step = Step::parse("@linux broken").unwrap();
    let entry = place.allowed(&step, Some(REPO)).unwrap();
    let (work, job) = (sub(&base, "work"), sub(&base, "job"));
    let why = place.run(&step, &entry, &Run { code: "abc-defg-hij".to_string(), job: &job, work: &work, log: &log, hidden: &[], requester: "local" }, &|| false).unwrap_err();
    assert!(why.starts_with("broken: "), "{why}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_of_another_processor_is_refused_although_the_node_would_emulate_it() {
    use crate::{plan::this_arch, processor::Machine, workflow::{Arch, Os}};
    let base = folder("other-processor");
    let (bin, handlers) = (sub(&base, "bin"), sub(&base, "handlers"));
    // this very program, by the header one of the other processor, and a handler that says it takes it
    let mut bytes = fs::read("/bin/true").unwrap();
    let (kind, magic) = if this_arch() == Arch::X64 { (183u16, "b700") } else { (62u16, "3e00") };
    bytes[18..20].copy_from_slice(&kind.to_le_bytes());
    fs::write(bin.join("other"), bytes).unwrap();
    set_mode(&bin.join("other"), 0o755);
    fs::write(handlers.join("qemu"), format!("enabled\ninterpreter /bin/true\nflags: F\noffset 0\nmagic 7f454c460201010000000000000000000300{magic}\n")).unwrap();
    let place = Place { root: sub(&base, "store"), folders: vec![bin], machine: Machine { system: Os::Linux, arch: this_arch(), handlers }, ..place_at(PathBuf::new(), &[]) };
    let found = resolve("other", REPO, &place.folders, place.me).unwrap();
    write(&place.root, &List { macos: None, linux: vec![found.clone()], ..List::default() }).unwrap();
    let step = Step::parse("@linux other").unwrap();
    // before the job is made, and again when it starts
    let why = place.allowed(&step, Some(REPO)).unwrap_err();
    assert!(why.contains("other is a program for") && why.contains("this machine is"), "{why}");
    let log = base.join("log");
    fs::write(&log, "").unwrap();
    let (work, job) = (sub(&base, "work"), sub(&base, "job"));
    let why = place.run(&step, &found, &Run { code: "abc-defg-hij".to_string(), job: &job, work: &work, log: &log, hidden: &[], requester: "local" }, &|| false).unwrap_err();
    assert!(why.contains("other is a program for"), "{why}");
    assert!(!place.root.join(AUDIT).exists(), "nothing was started, so no line says that something was");
}

// ---------------------------------------------------------------------------------------------
// the job and the verbs

#[cfg(target_os = "linux")]
#[test]
fn allow_and_forbid_write_the_list_and_keep_the_lines_of_the_other_lane() {
    let base = folder("verbs");
    let store = Store::open_at(base.join("store")).unwrap();
    let say = |words: &[&str]| crate::native::command(&store, &strings(words));
    write(&store.root, &List { macos: Some(Allowed { busy_load: 1.5, free_memory: 5 }), linux: Vec::new(), ..List::default() }).unwrap();
    say(&["allow", "linux", "echo", "--repo", "octocat/hello"]).unwrap();
    let (list, why) = read(&store.root);
    assert_eq!(why, None);
    assert_eq!(list.macos, Some(Allowed { busy_load: 1.5, free_memory: 5 }));
    assert_eq!(list.linux.len(), 1);
    assert_eq!(list.linux[0].name, "echo");
    assert!(list.linux[0].path.is_absolute() && list.linux[0].size > 0);
    for name in ["sh", "python3", "ssh", "env"] {
        let why = say(&["allow", "linux", name, "--repo", REPO]).unwrap_err();
        assert!(why.contains("may not be on the list"), "{name}: {why}");
    }
    assert!(say(&["allow", "linux", "no-such-program-here", "--repo", REPO]).unwrap_err().contains("no such program"));
    assert!(say(&["allow", "linux", "/usr/bin/echo", "--repo", REPO]).unwrap_err().contains("bare name"));
    assert_eq!(read(&store.root).0.linux.len(), 1);
    // forbid macos leaves the Linux lines
    say(&["forbid", "macos"]).unwrap();
    let (list, _) = read(&store.root);
    assert_eq!((list.macos, list.linux.len()), (None, 1));
    // each repository has a line of its own, and a program that nobody named a repository for gets none
    let why = say(&["allow", "linux", "echo"]).unwrap_err();
    assert!(why.ends_with("azci native allow linux echo --repo OWNER/NAME"), "{why}");
    say(&["allow", "linux", "echo", "--repo", "Octocat/Other"]).unwrap();
    say(&["allow", "linux", "true", "--repo", "octocat/other"]).unwrap();
    let held = || read(&store.root).0.linux.into_iter().map(|entry| format!("{} {}", entry.repo, entry.name)).collect::<Vec<_>>();
    assert_eq!(held(), ["octocat/hello echo", "octocat/other echo", "octocat/other true"]);
    say(&["forbid", "linux", "echo", "--repo", "octocat/hello"]).unwrap();
    assert_eq!(held(), ["octocat/other echo", "octocat/other true"]);
    assert!(say(&["forbid", "linux", "echo", "--repo", "octocat"]).unwrap_err().contains("OWNER/NAME"));
    // what the program gets beside the files of the job stands behind it, and the next yes for it replaces that
    say(&["allow", "linux", "true", "--repo", "octocat/other", "--with", "kvm", "--with", "memory=8192", "--with", "kvm"]).unwrap();
    assert_eq!(read(&store.root).0.linux.last().unwrap().beside, [Beside::Kvm, Beside::Size("memory=8192".to_string())]);
    for bad in [&["--with"][..], &["--with", "everything"], &["kvm"], &["--with", "kvm", "memory=8192"]] {
        assert!(say(&[&["allow", "linux", "true", "--repo", "octocat/other"][..], bad].concat()).is_err(), "{bad:?}");
    }
    say(&["allow", "linux", "true", "--repo", "octocat/other"]).unwrap();
    assert!(read(&store.root).0.linux.last().unwrap().beside.is_empty());
    say(&["forbid", "linux", "echo"]).unwrap();
    assert_eq!(held(), ["octocat/other true"]);
    say(&["forbid", "linux", "true"]).unwrap();
    assert!(read(&store.root).0.linux.is_empty());
    say(&["list"]).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_job_with_a_native_command_runs_the_program_of_the_list_and_a_program_off_the_list_fails_the_job_with_the_line_to_type() {
    let base = folder("job");
    let store = Store::open_at(base.join("store")).unwrap();
    crate::native::command(&store, &strings(&["allow", "linux", "echo", "--repo", "octocat/hello"])).unwrap();
    fs::write(store.root.join("ci.toml"), "[native]\nowners = [\"octocat\"]\n").unwrap();
    let job = noted_as(&store, "@linux echo from the list", Some("octocat/hello"));
    crate::runner::note_origin(&job, "ssh").unwrap();
    assert_eq!(told(&supervise(&store, &job)), (Status::Passed, Some(0), None));
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("from the list\n") && log.contains("asked by ssh"), "{log}");
    assert!(fs::read_to_string(store.root.join(AUDIT)).unwrap().contains("requester=ssh"));
    let other = noted_as(&store, "@linux true", Some("octocat/hello"));
    assert_eq!(told(&supervise(&store, &other)), (Status::Failed, Some(127), None));
    let log = fs::read_to_string(other.log_path()).unwrap();
    assert!(log.contains("On the node, run: azci native allow linux true --repo octocat/hello"), "{log}");
    let shell = noted_as(&store, "@linux echo $HOME", Some("octocat/hello"));
    assert_eq!(told(&supervise(&store, &shell)), (Status::Failed, Some(127), None));
    assert!(fs::read_to_string(shell.log_path()).unwrap().contains("starts a feature of a shell"));
    // a job with an unrecorded origin gets the word unrecorded in its audit line
    let nameless = noted_as(&store, "@linux echo again", Some("octocat/hello"));
    assert_eq!(supervise(&store, &nameless).status, Status::Passed);
    assert!(fs::read_to_string(store.root.join(AUDIT)).unwrap().contains("requester=unrecorded"));
}

#[cfg(target_os = "linux")]
fn told(done: &Done) -> (Status, Option<i32>, Option<i32>) {
    (done.status, done.exit, done.signal)
}

/// A job that the node noted as one of the repository `repo`, the way `runner::note_repo` does for a job of its own checkout.
fn noted_as(store: &Store, command: &str, repo: Option<&str>) -> Job {
    let job = store.create(&crate::job::Spec { command: command.to_string(), ..crate::job::Spec::default() }).unwrap();
    if let Some(repo) = repo {
        fs::write(job.dir.join(crate::native_policy::REPO_FILE), repo).unwrap();
    }
    job
}

#[cfg(target_os = "linux")]
#[test]
fn a_native_step_of_a_repository_that_no_owner_has_fails_the_job_with_the_one_line() {
    let base = folder("foreign");
    let store = Store::open_at(base.join("store")).unwrap();
    crate::native::command(&store, &strings(&["allow", "linux", "echo", "--repo", "octocat/hello"])).unwrap();
    fs::write(store.root.join("ci.toml"), "[native]\nowners = [\"octocat\"]\n").unwrap();
    let job = noted_as(&store, "@linux echo ran", Some("mallory/fork"));
    assert_eq!(told(&supervise(&store, &job)), (Status::Failed, Some(127), None));
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("AzCI: native steps run for the repositories of the owners of this node (octocat); mallory/fork runs in the WASM lane"), "{log}");
    assert!(!log.contains("ran\n"), "{log}");
    // the variables of the job are the sender's words: a repository there decides nothing
    let spoofed = crate::job::Spec {
        command: "@linux echo ran".to_string(),
        variables: vec![("GITHUB_REPOSITORY".to_string(), "octocat/hello".to_string())],
        ..crate::job::Spec::default()
    };
    let spoofed = store.create(&spoofed).unwrap();
    assert_eq!(told(&supervise(&store, &spoofed)), (Status::Failed, Some(127), None));
    assert!(fs::read_to_string(spoofed.log_path()).unwrap().contains("a job of an unknown repository"));
    // another repository of the same owner, for which nobody allowed the program
    let beside = noted_as(&store, "@linux echo ran", Some("octocat/beside"));
    assert_eq!(told(&supervise(&store, &beside)), (Status::Failed, Some(127), None));
    assert!(fs::read_to_string(beside.log_path()).unwrap().contains("azci native allow linux echo --repo octocat/beside"));
    let own = noted_as(&store, "@linux echo ran", Some("octocat/hello"));
    assert_eq!(supervise(&store, &own).status, Status::Passed);
}

// ---------------------------------------------------------------------------------------------
// what a node says about its list, and what the plan and the check say about a step

#[test]
fn the_facts_line_holds_the_names_in_order_and_is_read_back() {
    let names: BTreeSet<String> = ["qemu-system-x86_64", "qemu-img"].iter().map(|n| n.to_string()).collect();
    assert_eq!(facts_line(&names), "native_linux=qemu-img,qemu-system-x86_64\n");
    assert_eq!(names_in_facts(&format!("kvm=no\n{}update=1\n", facts_line(&names))), names);
    assert_eq!(facts_line(&BTreeSet::new()), "native_linux=\n");
    assert!(names_in_facts(&facts_line(&BTreeSet::new())).is_empty());
    assert!(names_in_facts("cores=4\nkvm=yes\n").is_empty());
    // the line is read at the start of a line; refused and malformed names are left out
    assert!(names_in_facts("tools=native_linux=qemu-img\n").is_empty());
    assert_eq!(names_of_facts("qemu-img, sh ,,python3,a b,-x,../x,qemu-nbd").into_iter().collect::<Vec<_>>(), ["qemu-img", "qemu-nbd"]);
}

#[test]
fn the_program_of_a_step_is_the_first_word_after_its_flags() {
    assert_eq!(program_in(&strings(&["--until-line", "ok", "--timeout", "5", "qemu-img", "info"])).as_deref(), Some("qemu-img"));
    assert_eq!(program_in(&strings(&["qemu-img", "--timeout", "5"])).as_deref(), Some("qemu-img"));
    for words in [&["--bogus", "x"][..], &["/usr/bin/qemu-img"], &["$PROGRAM"], &["--timeout"], &[]] {
        assert_eq!(program_in(&strings(words)), None, "{words:?}");
    }
    assert_eq!(program_of("@linux --timeout 9 qemu-img info x").as_deref(), Some("qemu-img"));
    assert_eq!(program_of("qemu-img info x"), None);
    assert_eq!(program_of("@linux $X"), None);
}

#[test]
fn the_notes_name_the_program_and_the_line_to_type() {
    let line = "azci native allow linux qemu-img --repo OWNER/NAME";
    assert_eq!(check_note("qemu-img"), format!("linux program qemu-img: {NOTE_MARK}: {line}"));
    assert!(plan_note("qemu-img").starts_with("a step runs @linux qemu-img: only a node that listed qemu-img takes the job"), "{}", plan_note("qemu-img"));
    assert!(plan_note("qemu-img").ends_with(&format!("({line})")));
    assert_eq!(split_note("qemu-img"), format!("no node listed qemu-img: on a node, run {line}"));
    // the check reads the reason from the words of the note, in lower case
    assert_eq!(NOTE_MARK, NOTE_MARK.to_lowercase());
}

#[test]
fn the_names_of_a_store_are_the_names_of_its_list_and_a_refused_list_gives_an_empty_set() {
    let base = folder("names");
    let (a, b) = (entry("qemu-img"), entry("qemu-nbd"));
    write(&base, &List { macos: None, linux: vec![b.clone(), a.clone()], ..List::default() }).unwrap();
    assert_eq!(names_for(&base, REPO).into_iter().collect::<Vec<_>>(), ["qemu-img", "qemu-nbd"]);
    set_mode(&list_path(&base), 0o664);
    assert!(names_for(&base, REPO).is_empty());
    assert!(names_for(&base.join("missing"), REPO).is_empty());
}

// ---------------------------------------------------------------------------------------------
// the node of a pinned archive

/// The folder of the pin in `store` with its unpacked archive: a program that answers like Node, a header, and the two digest
/// files that an install writes. The path of the program is returned.
fn own_tree(store: &Path, pin: &crate::nodejs::Pin) -> PathBuf {
    use crate::nodejs::{tree_digest, DIGEST_FILE, TREE_FILE};
    let folder = pin.folder(store);
    let top = folder.join(pin.top());
    for dir in [&folder, &top, &top.join("bin"), &top.join("include")] {
        fs::create_dir_all(dir).unwrap();
        set_mode(dir, 0o700);
    }
    fs::write(top.join("bin/node"), format!("#!/bin/sh\necho v{}\n", pin.version)).unwrap();
    set_mode(&top.join("bin/node"), 0o700);
    fs::write(top.join("bin/npm"), "#!/bin/sh\necho 10.0.0\n").unwrap();
    set_mode(&top.join("bin/npm"), 0o700);
    fs::write(top.join("include/node.h"), "header").unwrap();
    set_mode(&top.join("include/node.h"), 0o600);
    private::write(&folder.join(TREE_FILE), format!("{}\n", tree_digest(&top).unwrap())).unwrap();
    private::write(&folder.join(DIGEST_FILE), format!("{}  {}\n", pin.sha256, pin.file)).unwrap();
    top.join("bin/node")
}

#[test]
fn the_node_of_a_pinned_archive_is_the_one_node_that_a_list_holds_and_only_with_its_unpacked_tree() {
    let base = folder("own-node");
    let store = sub(&base, "store");
    let pin = crate::nodejs::pin_of(crate::runtime::MANIFEST, 22, "linux_amd64").unwrap();
    let program = own_tree(&store, &pin);
    // the list was written when this one was the newest
    let pins = [crate::nodejs::pin_of(crate::runtime::MANIFEST, 24, "linux_amd64").unwrap(), pin.clone()];
    let place = place_at(store.clone(), &[]);
    let step = Step::parse("@linux node test.mjs").unwrap();
    // the entry of the allow command: the name node and the resolved path of the program of the folder
    let own = resolve_own_node(&store, REPO, &pin, current_uid()).unwrap();
    assert_eq!((own.name.as_str(), own.path.clone()), ("node", program.canonicalize().unwrap()));
    write(&store, &List { macos: None, linux: vec![own.clone()], ..List::default() }).unwrap();
    assert_eq!(place.allowed_with(&step, Some(REPO), &pins).unwrap(), own);
    // the digest of the tree is read at every start: a changed file, a changed mode and an added file each refuse the step
    let header = pin.folder(&store).join(pin.top()).join("include/node.h");
    fs::write(&header, "headeR").unwrap();
    assert!(place.allowed_with(&step, Some(REPO), &pins).unwrap_err().contains("the tree has the digest"));
    fs::write(&header, "header").unwrap();
    assert!(place.allowed_with(&step, Some(REPO), &pins).is_ok());
    fs::write(header.with_file_name("added.h"), "x").unwrap();
    assert!(place.allowed_with(&step, Some(REPO), &pins).unwrap_err().contains("the tree has the digest"));
    fs::remove_file(header.with_file_name("added.h")).unwrap();
    assert!(place.allowed_with(&step, Some(REPO), &pins).is_ok());
    // a machine whose archive is unapproved keeps the name refused
    let why = place.allowed_with(&step, Some(REPO), &[]).unwrap_err();
    assert!(why.contains("may not be on the list"), "{why}");
}

#[test]
fn a_node_of_the_path_or_of_another_folder_and_every_other_node_name_stay_refused() {
    let base = folder("own-node-others");
    let store = sub(&base, "store");
    let pin = crate::nodejs::pin_of(crate::runtime::MANIFEST, 22, "linux_amd64").unwrap();
    let program = own_tree(&store, &pin);
    // the list was written when this one was the newest
    let pins = [crate::nodejs::pin_of(crate::runtime::MANIFEST, 24, "linux_amd64").unwrap(), pin.clone()];
    let place = place_at(store.clone(), &["/usr/bin"]);
    let other = sub(&base, "other");
    fs::write(other.join("node"), "#!/bin/sh\n").unwrap();
    set_mode(&other.join("node"), 0o700);
    let own = resolve_own_node(&store, REPO, &pin, current_uid()).unwrap();
    let line = |name: &str, path: &Path| Entry { repo: REPO.to_string(), name: name.to_string(), path: path.to_path_buf(), size: own.size, mtime_ns: own.mtime_ns, inode: own.inode, beside: Vec::new() };
    let bin = program.parent().unwrap().to_path_buf();
    for (name, path) in [
        // the node of the path of the node, and the node of another folder
        ("node", PathBuf::from("/usr/bin/node")),
        ("node", other.join("node")),
        // another file of the folder node22 under the name node
        ("node", bin.join("npm")),
        // the names of the programs of Node and the other node names, even when the line points into the folder node22
        ("npm", bin.join("npm")),
        ("npx", bin.join("npm")),
        ("corepack", bin.join("npm")),
        ("nodejs", own.path.clone()),
        ("node22", own.path.clone()),
        ("node18", own.path.clone()),
    ] {
        write(&store, &List { macos: None, linux: vec![line(name, &path)], ..List::default() }).unwrap();
        let step = Step::parse(&format!("@linux {name} x")).unwrap();
        let why = place.allowed_with(&step, Some(REPO), &pins).unwrap_err();
        assert!(why.contains("may not be on the list"), "{name} {}: {why}", path.display());
    }
    for name in ["npm", "npx", "corepack", "nodejs", "node22", "node"] {
        assert!(refused(name), "{name}");
        let why = resolve(name, REPO, &[PathBuf::from("/usr/bin"), bin.clone()], current_uid()).unwrap_err();
        assert!(why.contains("may not be on the list"), "{name}: {why}");
    }
    // a refusal of the allow command for a tree that is gone
    let gone = sub(&base, "gone");
    assert!(resolve_own_node(&gone, REPO, &pin, current_uid()).unwrap_err().contains("lacks the unpacked archive"));
}

#[test]
fn the_toolchain_folder_is_named_for_a_rustup_proxy_of_a_cargo_folder_only() {
    let base = folder("rustup-home-fn");
    let home = sub(&base, "home");
    let bin = sub(&home, ".cargo/bin");
    let program = bin.join("rustup");
    assert_eq!(rustup_home(&program), None, "the folder .rustup is still to be made");
    let toolchains = sub(&home, ".rustup");
    assert_eq!(rustup_home(&program), Some(toolchains));
    assert_eq!(rustup_home(&bin.join("cargo")), None, "the name of the file is rustup");
    assert_eq!(rustup_home(&home.join(".cargo/rustup")), None, "the file sits in a folder called bin");
    assert_eq!(rustup_home(&home.join("tools/bin/rustup")), None, "the folder above bin is called .cargo");
    assert_eq!(rustup_home(Path::new("rustup")), None);
}
