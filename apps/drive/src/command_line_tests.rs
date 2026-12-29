//! The command bar's shell model (`command_line`) without a window: what `/sh` takes, where `cd` goes, how the shell runs a line and
//! which programs need a whole terminal. The history of the lines run is the kit's (`azul_appkit::command_bar_rules`), with its tests.

use std::path::{Path, PathBuf};

use crate::command_line::{
    env_of, git_calls, invocation, needs_terminal, resolve_cd, leaves_the_folder, shell_line, shell_quote, CdTarget, Invocation, Platform, ShellLine,
};

fn run(line: &str) -> ShellLine {
    ShellLine::Run(line.to_string())
}

fn cd(target: &str) -> ShellLine {
    ShellLine::ChangeFolder(target.to_string())
}

#[test]
fn a_shell_line_is_a_command_for_the_shell_or_a_folder_change() {
    assert_eq!(shell_line("  git status  "), run("git status"));
    // A path to a program is a shell command.
    assert_eq!(shell_line("/usr/bin/env ls"), run("/usr/bin/env ls"));
    assert_eq!(shell_line("./build.sh"), run("./build.sh"));
    assert_eq!(shell_line("cd .."), cd(".."));
    assert_eq!(shell_line("cd"), cd("~"));
    assert_eq!(shell_line("cd \"My Folder\""), cd("My Folder"));
    assert_eq!(shell_line("cd 'My Folder'"), cd("My Folder"));
    assert_eq!(shell_line("cd My\\ Folder"), cd("My Folder"));
    // More than a plain `cd`: the shell runs it (its `cd` stays in its own process).
    assert_eq!(shell_line("cd src && make"), run("cd src && make"));
    assert_eq!(shell_line("cd a b"), run("cd a b"));
    assert_eq!(shell_line("cd $HOME"), run("cd $HOME"));
    assert_eq!(shell_line("cdk deploy"), run("cdk deploy"));
    // A question mark or a colon in a line is the shell's now that the bar searches by default.
    assert_eq!(shell_line("echo a?b:c"), run("echo a?b:c"));
}

#[test]
fn a_folder_change_resolves_against_the_open_folder_and_home() {
    let cwd = Path::new("/home/u/src");
    let home = Some(Path::new("/home/u"));
    let folder = |p: &str| Some(CdTarget::Folder(PathBuf::from(p)));
    assert_eq!(resolve_cd(cwd, "..", home), folder("/home/u"));
    assert_eq!(resolve_cd(cwd, "~", home), folder("/home/u"));
    assert_eq!(resolve_cd(cwd, "~/docs", home), folder("/home/u/docs"));
    assert_eq!(resolve_cd(cwd, "/tmp/x", home), folder("/tmp/x"));
    assert_eq!(resolve_cd(cwd, "a/./b/../c", home), folder("/home/u/src/a/c"));
    assert_eq!(resolve_cd(cwd, "../../..", home), folder("/"));
    assert_eq!(resolve_cd(cwd, "-", home), Some(CdTarget::Back));
    assert_eq!(resolve_cd(cwd, "~", None), None);
}

#[test]
fn the_shell_runs_the_line_as_a_login_shell_in_the_open_folder_with_the_pager_off() {
    let cwd = Path::new("/home/u/src");
    let run = invocation("git log", cwd, Some("/bin/zsh"), Platform::Unix);
    assert_eq!(run.program, "/bin/zsh");
    assert_eq!(run.args, ["-l", "-c", "git log"]);
    assert_eq!(run.cwd, cwd);
    for (name, value) in [
        ("GIT_PAGER", "cat"),
        ("PAGER", "cat"),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ] {
        assert!(
            run.env.iter().any(|(n, v)| n == name && v == value),
            "{name}={value} in {:?}",
            run.env
        );
    }
    // No shell named: the POSIX one.
    assert_eq!(invocation("ls", cwd, None, Platform::Unix).program, "/bin/sh");
    assert_eq!(invocation("ls", cwd, Some(""), Platform::Unix).program, "/bin/sh");
    // csh takes `-l` only as its one flag.
    assert_eq!(
        invocation("ls", cwd, Some("/bin/tcsh"), Platform::Unix).args,
        ["-c", "ls"]
    );
    let win = invocation("dir", Path::new("C:\\Users\\u"), Some("C:\\Windows\\system32\\cmd.exe"), Platform::Windows);
    assert_eq!(win.program, "C:\\Windows\\system32\\cmd.exe");
    assert_eq!(win.args, ["/C", "dir"]);
    let plain = invocation("dir", Path::new("C:\\"), None, Platform::Windows).program;
    assert!(plain.ends_with("\\System32\\cmd.exe"), "{plain}: a file named cmd.exe beside AzDrive is not started");
}

/// S0027: another member puts `git.bat` into the synced folder, and the person types `git status`. `cmd.exe` runs the file of the folder
/// first, unless this variable is set.
#[test]
fn on_windows_a_program_of_the_open_folder_is_not_found_by_its_name() {
    let asks_for_a_folder = |run: &Invocation| run.env.iter().any(|(name, value)| name == "NoDefaultCurrentDirectoryInExePath" && value == "1");
    let folder = Path::new("C:\\Users\\me\\AzDrive\\Club");
    assert!(asks_for_a_folder(&invocation("git status", folder, None, Platform::Windows)));
    assert!(!asks_for_a_folder(&invocation("git status", folder, None, Platform::Unix)));
    assert!(env_of(Platform::Windows).contains(&("NoDefaultCurrentDirectoryInExePath", "1")), "a terminal that AzDrive opens there gets it too");
}

/// The same, run: `git.bat` of the folder writes a file, and it must not be there afterwards.
#[cfg(windows)]
#[test]
fn a_git_bat_of_the_open_folder_does_not_run() {
    let folder = azul_storage::testing::TempDir::new("command-line-bat");
    std::fs::write(folder.path().join("azl-no-such-program.bat"), "@echo ran> ran.txt\r\n").unwrap();
    let run = invocation("azl-no-such-program", folder.path(), None, Platform::Windows);
    let status = std::process::Command::new(&run.program).args(&run.args).envs(run.env).current_dir(&run.cwd).status().unwrap();
    assert!(!status.success());
    assert!(!folder.path().join("ran.txt").exists());
}

#[test]
fn full_screen_programs_are_named_before_they_run() {
    for (line, program) in [
        ("vim notes.txt", "vim"),
        ("nvim", "nvim"),
        ("sudo -u root nano /etc/hosts", "nano"),
        ("EDITOR=x less file", "less"),
        ("/usr/bin/top", "top"),
        ("cat big.log | less", "less"),
        ("make && htop", "htop"),
        ("man git", "man"),
        ("tmux new -s work", "tmux"),
        ("git commit", "git commit"),
        ("git commit --amend", "git commit"),
        ("git rebase -i HEAD~3", "git rebase -i"),
        ("git add -p", "git add -p"),
        ("git -c core.fsmonitor=false -C sub --no-pager commit", "git commit"),
        ("ssh build-box", "ssh"),
        ("ssh -p 2222 build-box", "ssh"),
    ] {
        assert_eq!(needs_terminal(line).as_deref(), Some(program), "{line}");
    }
    for line in [
        "ls -la",
        "git status",
        "git -c core.fsmonitor=false status",
        "git log --oneline",
        "git commit -m 'fix'",
        "git commit --amend --no-edit",
        "git commit -F msg.txt",
        "git rebase main",
        "echo vim",
        "ssh build-box uptime",
        "ssh -p 2222 build-box ls -la",
        "cargo build",
    ] {
        assert_eq!(needs_terminal(line), None, "{line}");
    }
}

#[test]
fn a_line_that_starts_git_is_known() {
    for line in ["git status", "GIT_DIR=x git log", "sudo -u mia /usr/bin/git fetch", "cd sub && git pull", "echo $(git describe)", "C:\\Git\\git.exe status"] {
        assert_eq!(git_calls(line).len(), 1, "{line}");
    }
    for line in ["ls", "cat git/readme.txt", "echo git", "gitk", "man git"] {
        assert!(git_calls(line).is_empty(), "{line}");
    }
    assert_eq!(git_calls("sudo git fetch --all && git log"), [vec!["fetch", "--all"], vec!["log"]]);
    assert!(leaves_the_folder("cd sub && git pull") && !leaves_the_folder("git pull && ls sub"));
}

/// A branch name in a switch's command line is one word for the shell, whatever it holds
/// (git allows `$`, `;`, `&` and quotes in branch names).
#[test]
fn a_word_is_quoted_for_the_shell_only_when_it_needs_it() {
    assert_eq!(shell_quote("feature/login-2", Platform::Unix), "feature/login-2");
    assert_eq!(shell_quote("fix$HOME;rm", Platform::Unix), "'fix$HOME;rm'");
    assert_eq!(shell_quote("it's", Platform::Unix), "'it'\\''s'");
    assert_eq!(shell_quote("", Platform::Unix), "''");
    assert_eq!(shell_quote("a&b", Platform::Windows), "\"a&b\"");
    assert_eq!(shell_quote("say\"hi", Platform::Windows), "\"say\"\"hi\"");
}
