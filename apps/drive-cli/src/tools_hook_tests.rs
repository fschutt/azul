//! `azdrive hook`: the text of the units, the choice of the scheduler, and install, status and
//! uninstall against a folder that stands for `/`, with pretend `systemctl`, `crontab` and `id`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde_json::Value;

use crate::{
    tools::{
        exit,
        hook::{self, Facts, Scheduler},
        platform::Os,
        proc::ProcSpec,
        schedule,
        units::{self, Change, Scope, UnitInput},
    },
    tools_harness::{mode_of, Effect, Program, World},
};

const PATH: &str = "/usr/local/bin:/usr/bin:/bin";

fn tool(stdout: &[u8]) -> Program {
    Program {
        stdout: stdout.to_vec(),
        ..Program::default()
    }
}

/// A computer with systemd, cron.d and crontab, `id -u` printing `uid`.
fn computer(name: &str, uid: &str) -> World {
    let mut w = World::bare(name);
    w.parts.vars.remove("AZDRIVE_STATE_DIR");
    w.set("HOME", "/home/tester");
    w.set("USER", "tester");
    w.set("PATH", PATH);
    for dir in ["run/systemd/system", "etc/systemd/system", "etc/cron.d", "etc/azdrive", "home/tester", "usr/local/bin", "opt/my tools"] {
        fs::create_dir_all(w.path("root").join(dir)).unwrap();
    }
    for program in ["usr/local/bin/azdrive", "opt/my tools/azdrive"] {
        fs::write(w.path("root").join(program), b"").unwrap();
    }
    w.program("id", tool(format!("{uid}\n").as_bytes()));
    w.program("systemctl", Program::default());
    w
}

fn root_computer(name: &str) -> World {
    computer(name, "0")
}

fn at(w: &World, logical: &str) -> PathBuf {
    w.path("root").join(logical.trim_start_matches('/'))
}

fn read(w: &World, logical: &str) -> String {
    fs::read_to_string(at(w, logical)).unwrap_or_else(|e| panic!("{logical}: {e}"))
}

fn login_in(w: &World, config_dir: &str) {
    w.write(&format!("root/{}/link.json", config_dir.trim_start_matches('/')), b"{}");
    w.write(&format!("root/{}/recipient.pub", config_dir.trim_start_matches('/')), b"{}");
}

/// The programs started so far, without the `id` that asks who runs.
fn runs(w: &World) -> Vec<String> {
    w.starts()
        .iter()
        .filter(|s| s.program != "id")
        .map(|s| format!("{} {}", s.program, s.args.join(" ")))
        .collect()
}

/// A pretend crontab: what `crontab -l` prints, and what `crontab FILE` was given last.
fn crontab(w: &World, current: &str) -> Arc<Mutex<Option<String>>> {
    let saved: Arc<Mutex<Option<String>>> = Arc::default();
    let sink = Arc::clone(&saved);
    let effect: Effect = Arc::new(move |spec| match spec.args.first().map(String::as_str) {
        Some("-l") => {}
        Some("-r") => *sink.lock().unwrap() = Some(String::new()),
        Some(file) => *sink.lock().unwrap() = Some(fs::read_to_string(file).unwrap()),
        None => {}
    });
    w.program(
        "crontab",
        Program {
            stdout: current.as_bytes().to_vec(),
            effect: Some(effect),
            ..Program::default()
        },
    );
    saved
}

const JOB: [&str; 7] = ["--", "backup", "db", "postgres", "shop", "--keep-daily", "7"];

fn job_args() -> &'static [&'static str] {
    &JOB
}

fn install(w: &mut World, extra: &[&str]) -> crate::tools_harness::Out {
    let mut args = vec!["hook", "install", "nightly"];
    args.extend_from_slice(extra);
    args.extend_from_slice(job_args());
    w.run(&args, b"")
}

/// A job of the system says as whom it runs.
fn install_for_root(w: &mut World, extra: &[&str]) -> crate::tools_harness::Out {
    install(w, &[&["--run-as", "root"][..], extra].concat())
}

fn schedule_default() -> schedule::Schedule {
    schedule::parse(None, None, None).unwrap()
}

/// `--every`, `--at`, `--on`, and what the schedule says in words, for systemd and for cron.
type Row = (Option<&'static str>, Option<&'static str>, Option<&'static str>, &'static str, &'static str, &'static str);

#[test]
fn a_schedule_has_one_meaning_in_every_scheduler() {
    let rows: &[Row] = &[
        (None, None, None, "every day at 03:15", "*-*-* 03:15:00", "15 3 * * *"),
        (Some("hour"), None, None, "every hour at minute 15", "*-*-* *:15:00", "15 * * * *"),
        (Some("hourly"), Some(":05"), None, "every hour at minute 05", "*-*-* *:05:00", "5 * * * *"),
        (Some("week"), Some("04:30"), Some("mon"), "every Mon at 04:30", "Mon *-*-* 04:30:00", "30 4 * * 1"),
        (Some("week"), None, None, "every Sun at 03:15", "Sun *-*-* 03:15:00", "15 3 * * 0"),
        (Some("weekly"), Some("23:59"), Some("Saturday"), "every Sat at 23:59", "Sat *-*-* 23:59:00", "59 23 * * 6"),
        (Some("month"), Some("00:00"), Some("28"), "on day 28 of every month at 00:00", "*-*-28 00:00:00", "0 0 28 * *"),
        (Some("month"), None, None, "on day 1 of every month at 03:15", "*-*-01 03:15:00", "15 3 1 * *"),
    ];
    for (every, at, on, describe, calendar, cron) in rows {
        let s = schedule::parse(*every, *at, *on).unwrap_or_else(|e| panic!("{every:?} {at:?} {on:?}: {}", e.message));
        assert_eq!(s.describe(), *describe);
        assert_eq!(s.on_calendar(), *calendar);
        assert_eq!(s.cron_fields(), *cron);
    }
}

#[test]
fn a_schedule_that_is_not_one_is_refused() {
    for (every, at, on, word) in [
        (Some("fortnight"), None, None, "--every"),
        (None, Some("25:00"), None, "the hour"),
        (None, Some("3pm"), None, "HH:MM"),
        (None, Some("03:60"), None, "the minute"),
        (Some("week"), None, Some("someday"), "weekday"),
        (Some("month"), None, Some("29"), "1 to 28"),
        (Some("month"), None, Some("0"), "1 to 28"),
        (Some("day"), None, Some("mon"), "--on goes with"),
        (Some("hour"), Some("61"), None, "minute"),
    ] {
        let failure = schedule::parse(every, at, on).unwrap_err();
        assert_eq!(failure.exit, 64, "{every:?} {at:?} {on:?}");
        assert!(failure.message.contains(word), "{every:?} {at:?} {on:?}: {}", failure.message);
    }
}

fn input<'a>(
    schedule: &'a schedule::Schedule,
    exe: &'a Path,
    config: &'a Path,
    state: &'a Path,
    scope: Scope,
) -> UnitInput<'a> {
    UnitInput {
        job: "nightly",
        scope,
        exe,
        schedule,
        config_dir: config,
        state_dir: state,
        path_var: Some(PATH),
        run_as: None,
    }
}

#[test]
fn the_systemd_files_are_written_as_documented() {
    let s = schedule_default();
    let (exe, config, state) = (Path::new("/usr/local/bin/azdrive"), Path::new("/etc/azdrive"), Path::new("/var/lib/azdrive/nightly"));
    let mut i = input(&s, exe, config, state, Scope::System);
    assert_eq!(
        units::systemd_service(&i).unwrap(),
        "\
# azdrive-hook v1 job=nightly scope=system
# Written by `azdrive hook install`. The job itself: /etc/azdrive/jobs/nightly.job
# Remove it with: azdrive hook uninstall nightly --system
[Unit]
Description=azdrive backup job nightly
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/local/bin/azdrive backup run nightly
Environment=AZDRIVE_CONFIG_DIR=/etc/azdrive
Environment=AZDRIVE_STATE_DIR=/var/lib/azdrive/nightly
Environment=PATH=/usr/local/bin:/usr/bin:/bin
StateDirectory=azdrive/nightly
StateDirectoryMode=0700
Nice=10
NoNewPrivileges=yes
"
    );
    assert_eq!(
        units::systemd_timer(&i),
        "\
# azdrive-hook v1 job=nightly scope=system
# Written by `azdrive hook install`.
[Unit]
Description=azdrive backup job nightly (every day at 03:15)

[Timer]
OnCalendar=*-*-* 03:15:00
Persistent=true
Unit=azdrive-nightly.service

[Install]
WantedBy=timers.target
"
    );
    i.run_as = Some("postgres");
    assert!(units::systemd_service(&i).unwrap().contains("ExecStart=/usr/local/bin/azdrive backup run nightly\nUser=postgres\n"));
}

#[test]
fn a_path_with_a_space_or_a_percent_sign_is_quoted_for_systemd_and_refused_for_cron() {
    let s = schedule_default();
    let (config, state) = (Path::new("/etc/azdrive"), Path::new("/var/lib/azdrive/nightly"));
    let odd = Path::new("/opt/my tools/az%drive$");
    let i = input(&s, odd, config, state, Scope::System);
    let service = units::systemd_service(&i).unwrap();
    assert!(service.contains("ExecStart=\"/opt/my tools/az%%drive$$\" backup run nightly\n"), "{service}");
    for failure in [units::cron_d(&i).unwrap_err(), units::crontab_block(&i).unwrap_err()] {
        assert_eq!((failure.exit, failure.code.as_str()), (64, "unsafe-path"));
        assert!(failure.message.contains("--exe"), "{}", failure.message);
    }
    let newline = Path::new("/opt/a\nb");
    assert_eq!(units::systemd_service(&input(&s, newline, config, state, Scope::System)).unwrap_err().exit, 64);
}

#[test]
fn the_cron_files_are_written_as_documented() {
    let s = schedule_default();
    let (exe, config, state) = (Path::new("/usr/local/bin/azdrive"), Path::new("/etc/azdrive"), Path::new("/var/lib/azdrive/nightly"));
    let mut i = input(&s, exe, config, state, Scope::System);
    i.run_as = Some("postgres");
    assert_eq!(
        units::cron_d(&i).unwrap(),
        "\
# azdrive-hook v1 job=nightly scope=system
# Written by `azdrive hook install`. The job itself: /etc/azdrive/jobs/nightly.job
# Remove it with: azdrive hook uninstall nightly --system
SHELL=/bin/sh
PATH=/usr/local/bin:/usr/bin:/bin
AZDRIVE_CONFIG_DIR=/etc/azdrive
AZDRIVE_STATE_DIR=/var/lib/azdrive/nightly
15 3 * * * postgres /usr/local/bin/azdrive backup run nightly --quiet
"
    );
    let user = input(&s, exe, Path::new("/home/t/.config/azdrive"), Path::new("/home/t/.local/state/azdrive"), Scope::User);
    assert_eq!(
        units::crontab_block(&user).unwrap(),
        "\
# BEGIN azdrive-hook v1 job=nightly
# Written by `azdrive hook install`. Do not edit between BEGIN and END.
# Remove it with: azdrive hook uninstall nightly --user
15 3 * * * PATH=/usr/local/bin:/usr/bin:/bin /usr/local/bin/azdrive backup run nightly --quiet
# END azdrive-hook v1 job=nightly
"
    );
}

#[test]
fn only_a_path_cron_can_carry_goes_into_the_unit() {
    assert_eq!(units::usable_path("/usr/bin:/bin"), Some("/usr/bin:/bin".to_string()));
    assert_eq!(
        units::usable_path("/usr/bin:relative:/Applications/Visual Studio Code.app/bin:$HOME/bin:/bin"),
        Some("/usr/bin:/bin".to_string())
    );
    assert_eq!(units::usable_path("relative"), None);
    assert_eq!(units::usable_path(""), None);
}

#[test]
fn the_marker_names_the_job_and_only_that_job() {
    let text = "# azdrive-hook v1 job=nightly scope=system\nrest\n";
    assert!(units::is_marked(text, "nightly"));
    assert!(!units::is_marked(text, "night"), "a longer name is another job");
    assert!(!units::is_marked("# azdrive-hook v1 job=nightly2\n", "nightly"));
    assert!(!units::is_marked("no marker\n", "nightly"));
    assert!(!units::is_marked(&format!("{}# azdrive-hook v1 job=nightly\n", "x\n".repeat(9)), "nightly"), "only the first lines count");
    assert_eq!(units::marked_job(text), Some("nightly".to_string()));
    assert_eq!(units::marked_job("<!-- azdrive-hook v1 job=a_b-c -->"), Some("a_b-c".to_string()));
    assert_eq!(units::marked_job("# azdrive-hook v1 job=../x"), None);
    let longest = "n".repeat(48);
    for good in ["nightly", "a", "A_b-9", longest.as_str()] {
        assert!(units::valid_job(good), "{good}");
    }
    let long = "n".repeat(49);
    for bad in ["", "-x", "a b", "a.b", "a/b", "ä", long.as_str()] {
        assert!(!units::valid_job(bad), "{bad}");
    }
}

#[test]
fn a_block_of_the_crontab_is_added_replaced_and_removed_and_the_rest_stays() {
    let block = |cmd: &str| format!("# BEGIN azdrive-hook v1 job=nightly\n15 3 * * * {cmd}\n# END azdrive-hook v1 job=nightly\n");
    let mine = "MAILTO=me@example.org\n0 5 * * * /usr/bin/other\n";
    let (added, change) = units::upsert_block(mine, "nightly", &block("a")).unwrap();
    assert_eq!(change, Change::Added);
    assert_eq!(added, format!("{mine}{}", block("a")));
    let (same, change) = units::upsert_block(&added, "nightly", &block("a")).unwrap();
    assert_eq!((same.as_str(), change), (added.as_str(), Change::Unchanged));
    let (updated, change) = units::upsert_block(&format!("{added}1 1 * * * /after\n"), "nightly", &block("b")).unwrap();
    assert_eq!(change, Change::Updated);
    assert_eq!(updated, format!("{mine}{}1 1 * * * /after\n", block("b")));
    let (removed, found) = units::remove_block(&updated, "nightly").unwrap();
    assert!(found);
    assert_eq!(removed, format!("{mine}1 1 * * * /after\n"));
    let (none, found) = units::remove_block(mine, "nightly").unwrap();
    assert!(!found && none == mine);
    let (empty, found) = units::remove_block(&block("a"), "nightly").unwrap();
    assert!(found && empty.is_empty());
    let (no_newline, _) = units::upsert_block("0 5 * * * /x", "nightly", &block("a")).unwrap();
    assert!(no_newline.starts_with("0 5 * * * /x\n# BEGIN"));
    let (other, change) = units::upsert_block(&block("a"), "other", &block("a").replace("nightly", "other")).unwrap();
    assert_eq!(change, Change::Added, "the block of another job is not this one");
    assert!(other.contains("job=nightly") && other.contains("job=other"));

    let broken = "# BEGIN azdrive-hook v1 job=nightly\n15 3 * * * x\n";
    for failure in [units::upsert_block(broken, "nightly", &block("a")).unwrap_err(), units::remove_block(broken, "nightly").unwrap_err()] {
        assert_eq!((failure.exit, failure.code.as_str()), (78, "markers-broken"));
    }
    assert_eq!(units::block_schedule(&added, "nightly"), Some("15 3 * * *".to_string()));
}

#[test]
fn a_job_file_has_one_argument_per_line_and_refuses_what_would_break_that() {
    let args: Vec<String> = ["backup", "db", "postgres", "shop", "--pre", "mount /backup"].iter().map(|s| (*s).to_string()).collect();
    let text = units::job_file("nightly", &args).unwrap();
    assert_eq!(
        text,
        "# azdrive-hook v1 job=nightly\n# Written by `azdrive hook install`. One argument per line.\nbackup\ndb\npostgres\nshop\n--pre\nmount /backup\n"
    );
    for bad in ["", "two\nlines", "#comment", "   "] {
        let failure = units::job_file("nightly", &["backup".to_string(), bad.to_string()]).unwrap_err();
        assert_eq!(failure.exit, 64, "{bad:?}");
    }
}

fn facts() -> Facts {
    Facts {
        os: Os::Linux,
        systemd_dir: true,
        systemctl: true,
        systemd_user: true,
        cron_d: true,
        crontab: true,
        launchctl: false,
    }
}

#[test]
fn the_scheduler_is_chosen_by_what_the_computer_has() {
    let f = facts();
    let pick = |want, scope, f: &Facts| hook::choose(want, scope, f);
    assert_eq!(pick(None, Scope::System, &f).unwrap().0, Scheduler::Systemd);
    assert_eq!(pick(None, Scope::User, &f).unwrap().0, Scheduler::Systemd);
    assert!(pick(None, Scope::System, &f).unwrap().1.contains("/run/systemd/system"));
    assert_eq!(pick(Some(Scheduler::Cron), Scope::System, &f).unwrap().0, Scheduler::Cron);

    let no_systemd = Facts { systemd_dir: false, systemd_user: false, ..f };
    assert_eq!(pick(None, Scope::System, &no_systemd).unwrap().0, Scheduler::Cron);
    assert_eq!(pick(None, Scope::User, &no_systemd).unwrap().0, Scheduler::Cron);
    let no_systemctl = Facts { systemctl: false, ..f };
    assert_eq!(pick(None, Scope::System, &no_systemctl).unwrap().0, Scheduler::Cron, "a systemd directory without systemctl is not enough");
    let no_user_manager = Facts { systemd_user: false, ..f };
    assert_eq!(pick(None, Scope::User, &no_user_manager).unwrap().0, Scheduler::Cron);

    let nothing = Facts { systemd_dir: false, systemd_user: false, cron_d: false, crontab: false, ..f };
    for scope in [Scope::System, Scope::User] {
        let failure = pick(None, scope, &nothing).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (2, "no-scheduler"));
    }
    let failure = pick(Some(Scheduler::Systemd), Scope::System, &no_systemd).unwrap_err();
    assert_eq!(failure.code, "no-scheduler", "a scheduler that was asked for and is not there is not replaced by another");

    let windows = Facts { os: Os::Windows, ..f };
    assert_eq!(pick(None, Scope::System, &windows).unwrap_err().exit, 2);
}

#[test]
fn a_dry_run_prints_the_plan_and_changes_nothing() {
    let mut w = root_computer("hook-dry");
    let out = install_for_root(&mut w, &["--at", "03:15"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("azdrive hook install nightly: dry run, nothing is changed. Add --yes to do it."), "{text}");
    assert!(text.contains("scheduler  systemd (system scope): systemd: /run/systemd/system is there and systemctl is installed"), "{text}");
    assert!(text.contains("schedule   every day at 03:15 (local time)"), "{text}");
    assert!(text.contains("runs       /usr/local/bin/azdrive backup run nightly"), "{text}");
    for (state, path, mode) in [
        ("new", "/etc/azdrive/jobs/nightly.job", "644"),
        ("new", "/etc/systemd/system/azdrive-nightly.service", "644"),
        ("new", "/etc/systemd/system/azdrive-nightly.timer", "644"),
    ] {
        assert!(text.contains(&format!("{state:<10} {path} (mode {mode})")), "{path}: {text}");
    }
    assert!(text.contains("| backup\n| db\n| postgres\n| shop\n| --keep-daily\n| 7\n"), "{text}");
    assert!(text.contains("| ExecStart=/usr/local/bin/azdrive backup run nightly\n"), "{text}");
    assert!(text.contains("run        systemctl daemon-reload\n"), "{text}");
    assert!(text.contains("run        systemctl enable --now azdrive-nightly.timer\n"), "{text}");
    assert!(text.contains("warning: there is no login in /etc/azdrive"), "{text}");
    assert!(text.contains("warning: there is no public key in /etc/azdrive"), "{text}");
    assert!(runs(&w).is_empty(), "nothing was started: {:?}", runs(&w));
    assert!(files_below(&w.path("root/etc")).iter().all(|f| !f.contains("azdrive-nightly") && !f.contains("nightly.job")));
}

fn files_below(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path.display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

#[test]
fn a_dry_run_in_json_has_the_same_plan() {
    let mut w = root_computer("hook-dry-json");
    login_in(&w, "/etc/azdrive");
    let out = install_for_root(&mut w, &["--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.is_empty());
    let v = out.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["job"], "nightly");
    assert_eq!(v["scheduler"], "systemd");
    assert_eq!(v["scope"], "system");
    assert_eq!(v["schedule"], "every day at 03:15");
    assert_eq!(v["runs"], "/usr/local/bin/azdrive backup run nightly");
    assert_eq!(v["warnings"].as_array().unwrap().len(), 0, "{v}");
    let steps = v["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 5);
    assert_eq!(steps[0]["path"], "/etc/azdrive/jobs/nightly.job");
    assert_eq!(steps[0]["state"], "new");
    assert_eq!(steps[3]["command"][0], "systemctl");
    assert_eq!(steps[4]["command"][2], "--now");
}

#[test]
fn yes_writes_the_files_and_runs_the_commands() {
    let mut w = root_computer("hook-yes");
    login_in(&w, "/etc/azdrive");
    let out = install_for_root(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.is_empty(), "the report is on stderr");
    assert!(out.stderr.contains("wrote /etc/azdrive/jobs/nightly.job"), "{}", out.stderr);
    assert!(out.stderr.contains("ran systemctl enable --now azdrive-nightly.timer"), "{}", out.stderr);
    assert!(out.stderr.contains("installed nightly: systemd (system), every day at 03:15"), "{}", out.stderr);
    assert!(!out.stderr.contains("warning"), "{}", out.stderr);

    assert_eq!(
        read(&w, "/etc/azdrive/jobs/nightly.job"),
        "# azdrive-hook v1 job=nightly\n# Written by `azdrive hook install`. One argument per line.\nbackup\ndb\npostgres\nshop\n--keep-daily\n7\n"
    );
    assert!(read(&w, "/etc/systemd/system/azdrive-nightly.service").contains("ExecStart=/usr/local/bin/azdrive backup run nightly\n"));
    assert!(read(&w, "/etc/systemd/system/azdrive-nightly.timer").contains("OnCalendar=*-*-* 03:15:00\n"));
    for file in ["/etc/azdrive/jobs/nightly.job", "/etc/systemd/system/azdrive-nightly.service", "/etc/systemd/system/azdrive-nightly.timer"] {
        assert_eq!(mode_of(&at(&w, file)), 0o644, "{file}: the units are read by systemd, the job by the service user");
    }
    assert_eq!(runs(&w), ["systemctl daemon-reload", "systemctl enable --now azdrive-nightly.timer"]);
}

#[test]
fn installing_twice_changes_nothing_and_a_new_schedule_replaces_only_what_it_must() {
    let mut w = root_computer("hook-twice");
    login_in(&w, "/etc/azdrive");
    assert_eq!(install_for_root(&mut w, &["--yes"]).code, 0);
    let before = read(&w, "/etc/systemd/system/azdrive-nightly.timer");
    let again = install_for_root(&mut w, &["--yes"]);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert_eq!(again.stderr.matches("unchanged /").count(), 3, "{}", again.stderr);
    assert!(!again.stderr.contains("wrote "), "{}", again.stderr);
    assert_eq!(read(&w, "/etc/systemd/system/azdrive-nightly.timer"), before);
    let dry = install_for_root(&mut w, &[]);
    assert!(dry.out().contains("(already as it should be)"), "{}", dry.out());

    let changed = install_for_root(&mut w, &["--yes", "--every", "week", "--on", "mon", "--at", "04:00"]);
    assert_eq!(changed.code, 0, "{}", changed.stderr);
    assert!(read(&w, "/etc/systemd/system/azdrive-nightly.timer").contains("OnCalendar=Mon *-*-* 04:00:00\n"));
    assert!(changed.stderr.contains("unchanged /etc/azdrive/jobs/nightly.job"), "the job did not change: {}", changed.stderr);
    assert!(changed.stderr.contains("wrote /etc/systemd/system/azdrive-nightly.timer"), "{}", changed.stderr);
}

#[test]
fn a_file_that_azdrive_did_not_write_is_never_replaced_and_nothing_else_is_written_either() {
    let mut w = root_computer("hook-foreign");
    login_in(&w, "/etc/azdrive");
    let theirs = at(&w, "/etc/systemd/system/azdrive-nightly.timer");
    fs::write(&theirs, "[Timer]\nOnCalendar=hourly\n").unwrap();
    for extra in [&["--yes"][..], &[][..]] {
        let out = install_for_root(&mut w, extra);
        assert_eq!(out.code, 73, "{}", out.stderr);
        assert!(out.stderr.contains("azdrive-nightly.timer is there already, and azdrive did not write it"), "{}", out.stderr);
    }
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "[Timer]\nOnCalendar=hourly\n");
    assert!(!at(&w, "/etc/azdrive/jobs/nightly.job").exists(), "the refusal came before the first file was written");
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.service").exists());
    assert!(runs(&w).is_empty());
    let json = install_for_root(&mut w, &["--json"]);
    assert_eq!(json.code, 73);
    assert_eq!(json.json()["code"], "not-ours");

    fs::remove_file(&theirs).unwrap();
    w.write("root/etc/azdrive/jobs/nightly.job", b"backup\ndb\nsqlite\n/x.db\n");
    let job = install_for_root(&mut w, &["--yes"]);
    assert_eq!(job.code, 73, "a job file somebody wrote is not replaced: {}", job.stderr);
    assert!(job.stderr.contains("nightly.job is there already"), "{}", job.stderr);
}

#[test]
fn a_hand_written_job_can_be_scheduled_without_being_written() {
    let mut w = root_computer("hook-own-job");
    login_in(&w, "/etc/azdrive");
    w.write("root/etc/azdrive/jobs/nightly.job", b"backup\ndb\nsqlite\n/x.db\n");
    let out = w.run(&["hook", "install", "nightly", "--run-as", "root", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(read(&w, "/etc/azdrive/jobs/nightly.job"), "backup\ndb\nsqlite\n/x.db\n", "it is left as it is");
    assert!(at(&w, "/etc/systemd/system/azdrive-nightly.timer").is_file());

    let missing = w.run(&["hook", "install", "other", "--run-as", "root", "--yes"], b"");
    assert_eq!(missing.code, 66, "{}", missing.stderr);
    assert!(missing.stderr.contains("Give the backup after --"), "{}", missing.stderr);
}

#[test]
fn the_system_scope_needs_root_and_says_so_before_anything_happens() {
    let mut w = computer("hook-not-root", "1000");
    let dry = install_for_root(&mut w, &["--system"]);
    assert_eq!(dry.code, 0, "a dry run only says: {}", dry.stderr);
    assert!(dry.out().contains("warning: you are not root, so --yes is refused"), "{}", dry.out());
    let out = install_for_root(&mut w, &["--system", "--yes"]);
    assert_eq!(out.code, 77, "{}", out.stderr);
    assert!(out.stderr.contains("needs root") && out.stderr.contains("--user"), "{}", out.stderr);
    assert!(!at(&w, "/etc/azdrive/jobs/nightly.job").exists());
    assert!(runs(&w).is_empty());

    let conflict = install(&mut w, &["--system", "--user"]);
    assert_eq!(conflict.code, 64);
}

/// ada can write where the program lies and into a folder of the PATH: at the next backup she would be root (S0040).
#[cfg(unix)]
#[test]
fn a_job_of_root_starts_nothing_that_a_user_can_change() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = root_computer("hook-not-roots");
    login_in(&w, "/etc/azdrive");
    let ada = at(&w, "/home/ada/bin");
    fs::create_dir_all(&ada).unwrap();
    fs::write(ada.join("dump.sh"), b"").unwrap();
    fs::set_permissions(ada.join("dump.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&ada, fs::Permissions::from_mode(0o777)).unwrap();

    let theirs = install_for_root(&mut w, &["--yes", "--exe", "/home/ada/bin/azdrive"]);
    assert_eq!(theirs.code, exit::DENIED, "{}", theirs.stderr);
    assert!(theirs.stderr.contains("/home/ada/bin can be changed by others"), "{}", theirs.stderr);
    // the four ways past a look at files with the x bit: a script that is only read, one that comes later, a text, and `--pre`
    fs::set_permissions(ada.join("dump.sh"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::create_dir_all(at(&w, "/bin")).unwrap();
    fs::write(at(&w, "/bin/sh"), b"").unwrap();
    for (job, says) in [
        (&["--", "/bin/sh", "/home/ada/bin/dump.sh"][..], "/home/ada/bin can be changed by others"),
        (&["--", "/bin/sh", "/home/ada/later/dump.sh"], "/home/ada/later is not there"),
        (&["--", "/bin/sh", "-c", "/home/ada/bin/dump.sh --all"], "does not run a text"),
        (&["--pre", "/home/ada/bin/dump.sh", "--", "/bin/sh", "/bin/sh"], "/home/ada/bin can be changed by others"),
        (&["--post", "cd /home/ada && ./bin/dump.sh", "--", "/bin/sh", "/bin/sh"], "a text for a shell"),
        (&["--", "dump"], "needs its full path"),
        // with a key of ada she reads the backups of root
        (&["--recipient", "/home/ada/bin/ada.pub", "--", "/bin/sh", "/bin/sh"], "/home/ada/bin can be changed by others"),
    ] {
        let args = [&["hook", "install", "nightly", "--run-as", "root", "--yes", "--", "backup", "command", "--set", "x"][..], job].concat();
        let out = w.run(&args, b"");
        assert_eq!(out.code, exit::DENIED, "{job:?}: {}", out.stderr);
        assert!(out.stderr.contains(says), "{job:?} should say {says:?}: {}", out.stderr);
    }
    // and a job file that is there already
    w.write("root/etc/azdrive/jobs/nightly.job", b"backup\ncommand\n--set\nx\n--\n/bin/sh\n/home/ada/bin/dump.sh\n");
    let own = w.run(&["hook", "install", "nightly", "--run-as", "root", "--yes"], b"");
    assert_eq!(own.code, exit::DENIED, "{}", own.stderr);
    assert!(own.stderr.contains("/home/ada/bin can be changed by others"), "{}", own.stderr);
    fs::remove_file(at(&w, "/etc/azdrive/jobs/nightly.job")).unwrap();
    assert!(runs(&w).is_empty(), "nothing was started: {:?}", runs(&w));
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.service").exists());

    w.set("PATH", "/home/ada/bin:/usr/bin");
    let out = install_for_root(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("/home/ada/bin is not in the PATH of the job"), "{}", out.stderr);
    let unit = read(&w, "/etc/systemd/system/azdrive-nightly.service");
    assert!(unit.contains("Environment=PATH=/usr/bin\n"), "{unit}");
}

/// Root is no silent default: whoever wants it writes it.
#[test]
fn a_job_of_the_system_says_as_whom_it_runs() {
    let mut w = root_computer("hook-run-as-whom");
    login_in(&w, "/etc/azdrive");
    let silent = install(&mut w, &["--yes"]);
    assert_eq!(silent.code, exit::USAGE, "{}", silent.stderr);
    assert!(silent.stderr.contains("--run-as root"), "{}", silent.stderr);
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.service").exists());

    let written = install_for_root(&mut w, &["--yes"]);
    assert_eq!(written.code, 0, "{}", written.stderr);
    assert!(read(&w, "/etc/systemd/system/azdrive-nightly.service").contains("User=root\n"));
}

#[test]
fn a_user_without_root_gets_a_user_timer_and_a_note_about_lingering() {
    let mut w = computer("hook-user", "1000");
    let out = install(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let dir = "/home/tester/.config/systemd/user";
    let service = read(&w, &format!("{dir}/azdrive-nightly.service"));
    assert!(service.starts_with("# azdrive-hook v1 job=nightly scope=user\n"), "{service}");
    assert!(service.contains("Environment=AZDRIVE_CONFIG_DIR=/home/tester/.config/azdrive\n"), "{service}");
    assert!(service.contains("Environment=AZDRIVE_STATE_DIR=/home/tester/.local/state/azdrive\n"), "{service}");
    assert!(!service.contains("StateDirectory") && !service.contains("network-online"), "{service}");
    assert!(at(&w, &format!("{dir}/azdrive-nightly.timer")).is_file());
    assert!(at(&w, "/home/tester/.config/azdrive/jobs/nightly.job").is_file());
    assert_eq!(
        runs(&w),
        [
            "systemctl --user show-environment",
            "systemctl --user daemon-reload",
            "systemctl --user enable --now azdrive-nightly.timer"
        ]
    );
    assert!(out.stderr.contains("loginctl enable-linger tester"), "{}", out.stderr);
    assert!(out.stderr.contains("no login in /home/tester/.config/azdrive"), "{}", out.stderr);

    fs::create_dir_all(at(&w, "/var/lib/systemd/linger")).unwrap();
    fs::write(at(&w, "/var/lib/systemd/linger/tester"), "").unwrap();
    let again = install(&mut w, &["--yes"]);
    assert!(!again.stderr.contains("enable-linger"), "{}", again.stderr);
}

#[test]
fn without_a_user_manager_the_crontab_of_the_user_is_used_and_the_rest_of_it_stays() {
    let mut w = computer("hook-crontab", "1000");
    w.program(
        "systemctl",
        Program {
            code: 1,
            stderr: "Failed to connect to bus".to_string(),
            ..Program::default()
        },
    );
    let mine = "MAILTO=me@example.org\n0 5 * * * /usr/bin/other\n";
    let saved = crontab(&w, mine);
    let dry = install(&mut w, &[]);
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    assert!(dry.out().contains("scheduler  cron (user scope): cron: crontab is installed"), "{}", dry.out());
    assert!(dry.out().contains("a block in the crontab of this user"), "{}", dry.out());
    assert!(saved.lock().unwrap().is_none(), "a dry run does not set the crontab");

    let out = install(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let block = "# BEGIN azdrive-hook v1 job=nightly\n# Written by `azdrive hook install`. Do not edit between BEGIN and END.\n# Remove it with: azdrive hook uninstall nightly --user\n15 3 * * * PATH=/usr/local/bin:/usr/bin:/bin /usr/local/bin/azdrive backup run nightly --quiet\n# END azdrive-hook v1 job=nightly\n";
    let new = saved.lock().unwrap().clone().unwrap();
    assert_eq!(new, format!("{mine}{block}"));
    assert!(at(&w, "/home/tester/.config/azdrive/jobs/nightly.job").is_file());
    let start = w.starts().into_iter().find(|s| s.program == "crontab" && s.args != ["-l"]).unwrap();
    assert_eq!(start.args.len(), 1, "crontab gets a file, not the text");
    assert!(!Path::new(&start.args[0]).exists(), "the file of the new crontab is removed again");

    let saved = crontab(&w, &new);
    let again = install(&mut w, &["--yes"]);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert!(again.stderr.contains("unchanged the crontab"), "{}", again.stderr);
    assert!(saved.lock().unwrap().is_none(), "an unchanged crontab is not set again");

    let weekly = install(&mut w, &["--yes", "--every", "week", "--on", "fri", "--at", "22:30"]);
    assert_eq!(weekly.code, 0, "{}", weekly.stderr);
    let newer = saved.lock().unwrap().clone().unwrap();
    assert!(newer.starts_with(mine), "{newer}");
    assert!(newer.contains("30 22 * * 5 PATH="), "{newer}");
    assert_eq!(newer.matches("BEGIN azdrive-hook").count(), 1, "the block is replaced, not added again");
}

#[test]
fn a_user_with_no_crontab_yet_gets_one() {
    let mut w = computer("hook-no-crontab", "1000");
    w.program("systemctl", Program { code: 1, ..Program::default() });
    let saved: Arc<Mutex<Option<String>>> = Arc::default();
    let sink = Arc::clone(&saved);
    w.program(
        "crontab",
        Program {
            stderr: "no crontab for tester".to_string(),
            code_when: Some(Arc::new(|spec: &ProcSpec| i32::from(spec.args == ["-l"]))),
            effect: Some(Arc::new(move |spec: &ProcSpec| {
                if spec.args != ["-l"] {
                    *sink.lock().unwrap() = Some(fs::read_to_string(&spec.args[0]).unwrap());
                }
            })),
            ..Program::default()
        },
    );
    let out = install(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = saved.lock().unwrap().clone().unwrap();
    assert!(text.starts_with("# BEGIN azdrive-hook v1 job=nightly\n"), "the crontab was empty, the block is all of it: {text}");
    assert_eq!(text.matches("# BEGIN azdrive-hook").count(), 1);

    let broken = computer("hook-crontab-broken", "1000");
    broken.program("systemctl", Program { code: 1, ..Program::default() });
    broken.program(
        "crontab",
        Program {
            code: 1,
            stderr: "crontab: cannot open the spool".to_string(),
            ..Program::default()
        },
    );
    let mut broken = broken;
    let out = install(&mut broken, &["--yes"]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("crontab -l ended with status 1: crontab: cannot open the spool"), "{}", out.stderr);
}

#[test]
fn root_without_systemd_gets_a_file_of_cron_d_with_the_user_column() {
    let mut w = root_computer("hook-cron-d");
    login_in(&w, "/etc/azdrive");
    fs::remove_dir_all(at(&w, "/run/systemd/system")).unwrap();
    let out = install(&mut w, &["--yes", "--run-as", "postgres"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = read(&w, "/etc/cron.d/azdrive-nightly");
    assert!(text.starts_with("# azdrive-hook v1 job=nightly scope=system\n"), "{text}");
    assert!(text.ends_with("15 3 * * * postgres /usr/local/bin/azdrive backup run nightly --quiet\n"), "{text}");
    assert_eq!(mode_of(&at(&w, "/etc/cron.d/azdrive-nightly")), 0o644);
    assert!(runs(&w).is_empty(), "cron needs no command: {:?}", runs(&w));
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.timer").exists());
    assert!(out.stderr.contains("installed nightly: cron (system), every day at 03:15"), "{}", out.stderr);

    let forced = install_for_root(&mut w, &["--scheduler", "systemd"]);
    assert_eq!(forced.code, 2, "systemd was asked for and is not running: {}", forced.stderr);
}

#[test]
fn no_scheduler_is_a_refusal_that_points_to_print() {
    let mut w = root_computer("hook-none");
    fs::remove_dir_all(at(&w, "/run/systemd/system")).unwrap();
    fs::remove_dir_all(at(&w, "/etc/cron.d")).unwrap();
    let out = install_for_root(&mut w, &["--yes"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("azdrive hook print"), "{}", out.stderr);
    assert!(out.stderr.contains("backup run JOB"), "{}", out.stderr);
}

#[test]
fn the_arguments_of_an_install_are_checked() {
    let mut w = root_computer("hook-usage");
    let cases: &[(&[&str], &str)] = &[
        (&["hook", "install"], "name the job"),
        (&["hook", "install", "a b"], "not a name for a job"),
        (&["hook", "install", "x", "--every", "year"], "--every"),
        (&["hook", "install", "x", "--scheduler", "windows", "--", "backup", "db", "sqlite", "/x.db"], "systemd, cron or launchd"),
        (&["hook", "install", "x", "--run-as", "-root", "--", "backup", "db", "sqlite", "/x.db"], "not a user name"),
        (&["hook", "install", "x", "--user", "--run-as", "postgres", "--", "backup", "db", "sqlite", "/x.db"], "system scope"),
        (&["hook", "install", "x", "--exe", "azdrive", "--", "backup", "db", "sqlite", "/x.db"], "absolute path"),
        (&["hook", "install", "x", "--user", "--exe", "azdrive", "--", "backup", "db", "sqlite", "/x.db"], "absolute path"),
        (&["hook", "install", "x", "--user", "--", "backup", "db", "sqlite", "app.db"], "sqlite file takes an absolute path"),
        (&["hook", "install", "x", "--", "put", "-", "a"], "starts with backup db"),
        (&["hook", "install", "x", "--", "backup", "run", "y"], "starts with backup db"),
        (&["hook", "install", "x", "--", "backup", "db", "postgres", "shop", "--password-file", "pw"], "absolute path"),
        (&["hook", "install", "x", "--", "backup", "db", "postgres", "shop", "--recipient=key.pub"], "absolute path"),
        (&["hook", "install", "x", "--", "backup", "db", "sqlite", "app.db"], "sqlite file takes an absolute path"),
        // An old job with commands for the sqlite3 program: the installer names the job and what to remove.
        (&["hook", "install", "nightly", "--", "backup", "db", "sqlite", "/x.db", "--", "-cmd", ".timeout 5"], "the job nightly: "),
        (&["hook", "install", "nightly", "--", "backup", "db", "sqlite", "/x.db", "--", "-cmd", ".timeout 5"], "-- -cmd .timeout 5"),
        (&["hook", "print", "nightly", "--", "backup", "db", "sqlite", "/x.db", "--", "-cmd"], "the job nightly: "),
        (&["hook", "status", "a", "b"], "name one job"),
        (&["hook", "uninstall"], "name the job"),
        (&["hook", "print", "x", "--scheduler", "windows"], "systemd, cron or launchd"),
    ];
    for (args, word) in cases {
        let out = w.run(args, b"");
        assert_eq!(out.code, 64, "{args:?}: {}", out.stderr);
        assert!(out.stderr.contains(word), "{args:?} should say {word:?}: {}", out.stderr);
    }
    let comment = w.run(&["hook", "install", "x", "--user", "--", "backup", "command", "--set", "a", "--pre", "#x", "--", "tar"], b"");
    assert_eq!(comment.code, 64, "{}", comment.stderr);
    assert_eq!(runs(&w), Vec::<String>::new());
}

#[test]
fn a_path_with_a_space_is_quoted_for_systemd_and_refused_for_cron_in_an_install() {
    let mut w = root_computer("hook-exe-space");
    let out = install_for_root(&mut w, &["--yes", "--exe", "/opt/my tools/azdrive"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(read(&w, "/etc/systemd/system/azdrive-nightly.service").contains("ExecStart=\"/opt/my tools/azdrive\" backup run nightly\n"));
    let cron = install_for_root(&mut w, &["--scheduler", "cron", "--exe", "/opt/my tools/azdrive"]);
    assert_eq!(cron.code, 64, "{}", cron.stderr);
    assert!(cron.stderr.contains("--exe"), "{}", cron.stderr);
}

#[test]
fn print_shows_the_files_and_reads_nothing_of_this_computer() {
    let mut w = World::bare("hook-print");
    w.set("HOME", "/home/tester");
    let out = w.run(&["hook", "print", "nightly", "--every", "week", "--on", "sun", "--", "backup", "db", "sqlite", "/var/lib/app/app.db"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("### /etc/azdrive/jobs/nightly.job\n# azdrive-hook v1 job=nightly\n"), "{text}");
    assert!(text.contains("### /etc/systemd/system/azdrive-nightly.service\n"), "{text}");
    assert!(text.contains("### /etc/systemd/system/azdrive-nightly.timer\n"), "{text}");
    assert!(text.contains("OnCalendar=Sun *-*-* 03:15:00\n"), "{text}");
    assert!(text.contains("### run: systemctl enable --now azdrive-nightly.timer\n"), "{text}");
    assert!(w.starts().is_empty(), "nothing was started");

    let cron = w.run(&["hook", "print", "nightly", "--scheduler", "cron", "--user"], b"");
    assert_eq!(cron.code, 0, "{}", cron.stderr);
    assert!(cron.out().contains("### add to the crontab (crontab -e)\n# BEGIN azdrive-hook v1 job=nightly\n"), "{}", cron.out());
    let json = w.run(&["hook", "print", "nightly", "--json"], b"");
    assert_eq!(json.json()["steps"].as_array().unwrap().len(), 4, "{}", json.out());
}

fn status_text(timer: &str) -> Program {
    Program {
        stdout: timer.as_bytes().to_vec(),
        ..Program::default()
    }
}

#[test]
fn status_shows_the_hook_its_next_run_and_the_last_backup() {
    let mut w = root_computer("hook-status");
    login_in(&w, "/etc/azdrive");
    assert_eq!(install_for_root(&mut w, &["--yes"]).code, 0);
    w.program(
        "systemctl",
        status_text("UnitFileState=enabled\nActiveState=active\nNextElapseUSecRealtime=Thu 2026-12-10 03:15:00 CET\nLastTriggerUSec=Wed 2026-12-09 03:15:01 CET\nResult=success\n"),
    );
    w.write(
        "root/var/lib/azdrive/nightly/status/postgres-shop.json",
        br#"{"version":1,"set":"postgres-shop","ok":true,"finished":1796810400,"key":"backups/postgres-shop/20261209T100000Z.pgdump.azb"}"#,
    );
    let out = w.run(&["hook", "status"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("nightly: systemd (system scope), enabled, active\n"), "{text}");
    assert!(text.contains("  schedule: *-*-* 03:15:00\n"), "{text}");
    assert!(text.contains("  next run: Thu 2026-12-10 03:15:00 CET\n"), "{text}");
    assert!(text.contains("  last run: Wed 2026-12-09 03:15:01 CET, result success\n"), "{text}");
    assert!(text.contains("  file: /etc/systemd/system/azdrive-nightly.timer\n"), "{text}");
    assert!(
        text.contains("backup postgres-shop (nightly, system scope): ok at 2026-12-09 10:00:00 UTC, backups/postgres-shop/20261209T100000Z.pgdump.azb\n"),
        "{text}"
    );

    let json = w.run(&["hook", "status", "nightly", "--json"], b"");
    let lines = json.json_lines();
    assert_eq!(lines[0]["kind"], "hook");
    assert_eq!(lines[0]["job"], "nightly");
    assert_eq!(lines[0]["scheduler"], "systemd");
    assert_eq!(lines[0]["details"]["ActiveState"], "active");
    assert_eq!(lines[1]["kind"], "run");
    assert_eq!(lines[1]["status"]["set"], "postgres-shop");

    let none = w.run(&["hook", "status", "other"], b"");
    assert_eq!(none.code, 0);
    assert!(none.out().contains("no hook other is installed here"), "{}", none.out());
}

#[test]
fn status_sees_the_cron_hooks_too_and_needs_no_root() {
    let mut w = root_computer("hook-status-cron");
    login_in(&w, "/etc/azdrive");
    fs::remove_dir_all(at(&w, "/run/systemd/system")).unwrap();
    assert_eq!(install_for_root(&mut w, &["--yes", "--at", "04:20"]).code, 0);
    fs::write(at(&w, "/etc/cron.d/azdrive-foreign"), "15 3 * * * root /bin/true\n").unwrap();
    w.program("id", tool(b"1000\n"));
    let block = "# BEGIN azdrive-hook v1 job=mine\n30 2 * * * /usr/local/bin/azdrive backup run mine --quiet\n# END azdrive-hook v1 job=mine\n";
    crontab(&w, block);
    let out = w.run(&["hook", "status"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("nightly: cron (system scope), installed\n  schedule: 20 4 * * *\n"), "{text}");
    assert!(text.contains("mine: cron (user scope), installed\n  schedule: 30 2 * * *\n"), "{text}");
    assert!(!text.contains("foreign"), "a file that azdrive did not write is not a hook of azdrive: {text}");
}

#[test]
fn uninstall_takes_away_what_install_made_and_nothing_else() {
    let mut w = root_computer("hook-uninstall");
    login_in(&w, "/etc/azdrive");
    assert_eq!(install_for_root(&mut w, &["--yes"]).code, 0);
    w.write("root/etc/azdrive/jobs/other.job", b"backup\ndb\nsqlite\n/x.db\n");
    let before = runs(&w).len();

    let dry = w.run(&["hook", "uninstall", "nightly"], b"");
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    let text = dry.out();
    assert!(text.contains("dry run, nothing is changed. Add --yes to do it."), "{text}");
    assert!(text.contains("run        systemctl disable --now azdrive-nightly.timer\n"), "{text}");
    assert!(text.contains("remove     /etc/systemd/system/azdrive-nightly.timer\n"), "{text}");
    assert!(text.contains("remove     /etc/azdrive/jobs/nightly.job\n"), "{text}");
    assert!(at(&w, "/etc/systemd/system/azdrive-nightly.timer").is_file());
    assert_eq!(runs(&w).len(), before, "a dry run starts nothing");

    let out = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("removed /etc/systemd/system/azdrive-nightly.service"), "{}", out.stderr);
    assert!(out.stderr.contains("uninstalled nightly (system scope)"), "{}", out.stderr);
    for gone in ["/etc/systemd/system/azdrive-nightly.service", "/etc/systemd/system/azdrive-nightly.timer", "/etc/azdrive/jobs/nightly.job"] {
        assert!(!at(&w, gone).exists(), "{gone}");
    }
    assert!(at(&w, "/etc/azdrive/jobs/other.job").is_file(), "another job's file is not touched");
    assert_eq!(&runs(&w)[before..], ["systemctl disable --now azdrive-nightly.timer", "systemctl daemon-reload"]);

    let again = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert!(again.out().contains("hook nightly is not installed here. Nothing to remove."), "{}", again.out());
}

#[test]
fn uninstall_keeps_the_job_on_request_and_leaves_foreign_files_alone() {
    let mut w = root_computer("hook-uninstall-keep");
    login_in(&w, "/etc/azdrive");
    assert_eq!(install_for_root(&mut w, &["--yes"]).code, 0);
    fs::write(at(&w, "/etc/systemd/system/azdrive-nightly.service"), "[Service]\nExecStart=/bin/true\n").unwrap();
    let out = w.run(&["hook", "uninstall", "nightly", "--yes", "--keep-job"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(at(&w, "/etc/azdrive/jobs/nightly.job").is_file(), "--keep-job");
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.timer").exists());
    assert_eq!(read(&w, "/etc/systemd/system/azdrive-nightly.service"), "[Service]\nExecStart=/bin/true\n");
    assert!(out.stderr.contains("azdrive-nightly.service is there and azdrive did not write it"), "{}", out.stderr);
}

#[test]
fn uninstall_needs_root_for_the_system_scope_and_a_failing_disable_does_not_leave_files_behind() {
    let mut w = root_computer("hook-uninstall-root");
    login_in(&w, "/etc/azdrive");
    assert_eq!(install_for_root(&mut w, &["--yes"]).code, 0);
    w.program("id", tool(b"1000\n"));
    let denied = w.run(&["hook", "uninstall", "nightly", "--system", "--yes"], b"");
    assert_eq!(denied.code, 77, "{}", denied.stderr);
    assert!(at(&w, "/etc/systemd/system/azdrive-nightly.timer").is_file());

    w.program("id", tool(b"0\n"));
    w.program(
        "systemctl",
        Program {
            code: 5,
            stderr: "Unit azdrive-nightly.timer not loaded.".to_string(),
            ..Program::default()
        },
    );
    let out = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(!at(&w, "/etc/systemd/system/azdrive-nightly.timer").exists());
    assert!(out.stderr.contains("not loaded"), "the failure of disable is said: {}", out.stderr);
}

#[test]
fn uninstall_of_a_crontab_block_leaves_the_other_lines_and_removes_an_empty_crontab() {
    let mut w = computer("hook-uninstall-crontab", "1000");
    w.program("systemctl", Program { code: 1, ..Program::default() });
    let mine = "0 5 * * * /usr/bin/other\n";
    let block = "# BEGIN azdrive-hook v1 job=nightly\n15 3 * * * /usr/local/bin/azdrive backup run nightly --quiet\n# END azdrive-hook v1 job=nightly\n";
    let saved = crontab(&w, &format!("{mine}{block}"));
    let out = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(saved.lock().unwrap().clone().unwrap(), mine);

    let saved = crontab(&w, block);
    let out = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(saved.lock().unwrap().clone(), Some(String::new()));
    assert!(w.starts().iter().any(|s| s.program == "crontab" && s.args == ["-r"]), "an empty crontab is removed");
}

#[test]
fn a_failing_step_says_what_ran_and_how_to_go_on() {
    let mut w = root_computer("hook-step-fails");
    login_in(&w, "/etc/azdrive");
    w.program(
        "systemctl",
        Program {
            code: 1,
            stderr: "Failed to enable unit: Access denied".to_string(),
            ..Program::default()
        },
    );
    let out = install_for_root(&mut w, &["--yes"]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("systemctl daemon-reload ended with status 1: Failed to enable unit: Access denied"), "{}", out.stderr);
    assert!(out.stderr.contains("Run the same command again"), "{}", out.stderr);
    assert!(at(&w, "/etc/systemd/system/azdrive-nightly.timer").is_file(), "the files that were written stay, they are azdrive's");

    w.program("systemctl", Program::default());
    let again = install_for_root(&mut w, &["--yes"]);
    assert_eq!(again.code, 0, "the second run goes on: {}", again.stderr);
}

#[cfg(unix)]
#[test]
fn a_folder_the_service_user_cannot_read_is_warned_about() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = root_computer("hook-unreadable");
    login_in(&w, "/etc/azdrive");
    fs::set_permissions(at(&w, "/etc/azdrive"), fs::Permissions::from_mode(0o700)).unwrap();
    let out = install(&mut w, &["--run-as", "postgres"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.out().contains("is not readable by others (mode 700), so postgres cannot read the job in it. Run: chmod 755 /etc/azdrive"), "{}", out.out());
}

#[test]
fn the_json_of_status_and_the_plan_are_values_not_text() {
    let mut w = root_computer("hook-json-values");
    let out = install(&mut w, &["--json", "--run-as", "postgres"]);
    let v: Value = out.json();
    assert_eq!(v["run_as"], "postgres");
    assert!(v["steps"][1]["content"].as_str().unwrap().contains("User=postgres\n"));
}

/// The calendar of a launchd job, as the keys of `StartCalendarInterval`.
#[test]
fn a_schedule_has_the_same_meaning_in_launchd() {
    type Row<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>, &'a [(&'a str, u8)]);
    let rows: &[Row] = &[
        (None, None, None, &[("Hour", 3), ("Minute", 15)]),
        (Some("hour"), Some(":05"), None, &[("Minute", 5)]),
        (Some("week"), Some("04:30"), Some("mon"), &[("Weekday", 1), ("Hour", 4), ("Minute", 30)]),
        (Some("week"), None, Some("sat"), &[("Weekday", 6), ("Hour", 3), ("Minute", 15)]),
        (Some("week"), None, None, &[("Weekday", 0), ("Hour", 3), ("Minute", 15)]),
        (Some("month"), Some("01:00"), Some("5"), &[("Day", 5), ("Hour", 1), ("Minute", 0)]),
    ];
    for (every, at, on, want) in rows {
        let s = schedule::parse(*every, *at, *on).unwrap();
        assert_eq!(&s.launchd_interval(), want, "{every:?} {at:?} {on:?}");
    }
}

#[test]
fn the_launchd_property_list_is_written_as_documented() {
    let s = schedule_default();
    let (exe, config, state) = (Path::new("/usr/local/bin/azdrive"), Path::new("/etc/azdrive"), Path::new("/var/lib/azdrive/nightly"));
    let log = Path::new("/var/lib/azdrive/nightly/azdrive-nightly.log");
    let mut i = input(&s, exe, config, state, Scope::System);
    assert_eq!(
        units::launchd_plist(&i, log).unwrap(),
        "\
<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!-- azdrive-hook v1 job=nightly scope=system -->
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
<dict>
\t<key>Label</key>
\t<string>io.azul.azdrive.nightly</string>
\t<key>ProgramArguments</key>
\t<array>
\t\t<string>/usr/local/bin/azdrive</string>
\t\t<string>backup</string>
\t\t<string>run</string>
\t\t<string>nightly</string>
\t</array>
\t<key>StartCalendarInterval</key>
\t<dict>
\t\t<key>Hour</key>
\t\t<integer>3</integer>
\t\t<key>Minute</key>
\t\t<integer>15</integer>
\t</dict>
\t<key>EnvironmentVariables</key>
\t<dict>
\t\t<key>AZDRIVE_CONFIG_DIR</key>
\t\t<string>/etc/azdrive</string>
\t\t<key>AZDRIVE_STATE_DIR</key>
\t\t<string>/var/lib/azdrive/nightly</string>
\t\t<key>PATH</key>
\t\t<string>/usr/local/bin:/usr/bin:/bin</string>
\t</dict>
\t<key>StandardErrorPath</key>
\t<string>/var/lib/azdrive/nightly/azdrive-nightly.log</string>
\t<key>StandardOutPath</key>
\t<string>/var/lib/azdrive/nightly/azdrive-nightly.log</string>
\t<key>ProcessType</key>
\t<string>Background</string>
\t<key>LowPriorityIO</key>
\t<true/>
</dict>
</plist>
"
    );
    i.run_as = Some("_postgres");
    assert!(units::launchd_plist(&i, log).unwrap().contains("\t</dict>\n\t<key>UserName</key>\n\t<string>_postgres</string>\n\t<key>StandardErrorPath</key>"));

    let tricky = Path::new("/Users/a&b/<x>/azdrive");
    let i = input(&s, tricky, config, state, Scope::User);
    let text = units::launchd_plist(&i, log).unwrap();
    assert!(text.contains("<string>/Users/a&amp;b/&lt;x&gt;/azdrive</string>"), "{text}");

    let mut i = input(&s, exe, config, state, Scope::System);
    i.job = "a--b";
    let failure = units::launchd_plist(&i, log).unwrap_err();
    assert_eq!(failure.exit, 64, "a comment of XML cannot hold two hyphens in a row");
    assert!(failure.message.contains("two hyphens"), "{}", failure.message);
}

/// A Mac: `launchctl` is there, a user is 501, and there is no systemd.
fn mac(name: &str) -> World {
    let mut w = computer(name, "501");
    w.parts.platform.os = Os::Macos;
    w.set("HOME", "/Users/tester");
    fs::remove_dir_all(at(&w, "/run/systemd/system")).unwrap();
    fs::create_dir_all(at(&w, "/Users/tester")).unwrap();
    fs::create_dir_all(at(&w, "/Library/LaunchDaemons")).unwrap();
    w.runner.table.lock().unwrap().remove("systemctl");
    w.program("launchctl", Program::default());
    w
}

const AGENT: &str = "/Users/tester/Library/LaunchAgents/io.azul.azdrive.nightly.plist";

#[test]
fn launchd_is_chosen_on_a_mac_and_nowhere_else() {
    let f = Facts { os: Os::Macos, launchctl: true, ..facts() };
    let pick = |want, scope, f: &Facts| hook::choose(want, scope, f);
    for scope in [Scope::System, Scope::User] {
        assert_eq!(pick(None, scope, &f).unwrap().0, Scheduler::Launchd, "launchd comes first on a Mac");
        assert_eq!(pick(Some(Scheduler::Cron), scope, &f).unwrap().0, Scheduler::Cron, "cron can still be asked for");
    }
    assert!(pick(None, Scope::System, &f).unwrap().1.contains("launchctl"));
    let linux = Facts { launchctl: true, ..facts() };
    assert_eq!(pick(None, Scope::System, &linux).unwrap().0, Scheduler::Systemd, "a launchctl on a Linux computer is not launchd");
    assert_eq!(pick(Some(Scheduler::Launchd), Scope::System, &linux).unwrap_err().code, "no-scheduler");
    let none = Facts { os: Os::Macos, launchctl: false, systemd_dir: false, systemd_user: false, cron_d: false, crontab: false, ..facts() };
    let failure = pick(None, Scope::User, &none).unwrap_err();
    assert!(failure.message.contains("launchd (launchctl) or crontab"), "{}", failure.message);
}

#[test]
fn a_dry_run_on_a_mac_prints_the_plist_and_the_launchctl_lines() {
    let mut w = mac("hook-mac-dry");
    let out = install(&mut w, &["--at", "02:30"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("scheduler  launchd (user scope): launchd: launchctl is installed\n"), "{text}");
    assert!(text.contains(&format!("new        {AGENT} (mode 644)\n")), "{text}");
    assert!(text.contains("| \t\t<key>Hour</key>\n| \t\t<integer>2</integer>\n| \t\t<key>Minute</key>\n| \t\t<integer>30</integer>\n"), "{text}");
    assert!(text.contains("run        launchctl bootout gui/501/io.azul.azdrive.nightly\n"), "{text}");
    assert!(text.contains(&format!("run        launchctl bootstrap gui/501 {AGENT}\n")), "{text}");
    assert!(!at(&w, AGENT).exists(), "a dry run writes nothing");
    assert!(runs(&w).is_empty(), "a dry run starts only `id`: {:?}", runs(&w));
}

#[test]
fn yes_on_a_mac_writes_the_agent_and_loads_it() {
    let mut w = mac("hook-mac");
    let out = install(&mut w, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let plist = read(&w, AGENT);
    assert!(plist.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- azdrive-hook v1 job=nightly scope=user -->\n"), "{plist}");
    assert!(plist.contains("<key>AZDRIVE_STATE_DIR</key>\n\t\t<string>/Users/tester/.local/state/azdrive</string>"), "{plist}");
    assert!(plist.contains("<string>/Users/tester/.local/state/azdrive/azdrive-nightly.log</string>"), "{plist}");
    assert_eq!(mode_of(&at(&w, AGENT)), 0o644);
    assert!(at(&w, "/Users/tester/.local/state/azdrive").is_dir(), "the folder of the log is made before launchd needs it");
    assert!(at(&w, "/Users/tester/.config/azdrive/jobs/nightly.job").is_file());
    assert_eq!(
        runs(&w),
        [
            "launchctl bootout gui/501/io.azul.azdrive.nightly".to_string(),
            format!("launchctl bootstrap gui/501 {AGENT}"),
        ]
    );

    // A job that is not loaded yet cannot be stopped, and that is no failure.
    let mut fresh = mac("hook-mac-fresh");
    fresh.program(
        "launchctl",
        Program {
            code: 1,
            stderr: "Boot-out failed: 5: Input/output error".to_string(),
            code_when: Some(Arc::new(|spec: &ProcSpec| i32::from(spec.args.first().map(String::as_str) == Some("bootout")))),
            ..Program::default()
        },
    );
    let out = install(&mut fresh, &["--yes"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(runs(&fresh).len(), 2);
}

#[test]
fn the_system_scope_on_a_mac_uses_the_daemons_folder_and_the_system_domain() {
    let mut w = computer("hook-mac-system", "0");
    w.parts.platform.os = Os::Macos;
    fs::remove_dir_all(at(&w, "/run/systemd/system")).unwrap();
    fs::create_dir_all(at(&w, "/Library/LaunchDaemons")).unwrap();
    w.runner.table.lock().unwrap().remove("systemctl");
    w.program("launchctl", Program::default());
    let out = install(&mut w, &["--yes", "--run-as", "_postgres"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let plist = read(&w, "/Library/LaunchDaemons/io.azul.azdrive.nightly.plist");
    assert!(plist.contains("<!-- azdrive-hook v1 job=nightly scope=system -->"), "{plist}");
    assert!(plist.contains("<key>UserName</key>\n\t<string>_postgres</string>"), "{plist}");
    assert_eq!(
        runs(&w),
        [
            "launchctl bootout system/io.azul.azdrive.nightly",
            "launchctl bootstrap system /Library/LaunchDaemons/io.azul.azdrive.nightly.plist"
        ]
    );
    assert_eq!(mode_of(&at(&w, "/var/lib/azdrive/nightly")), 0o755);
}

#[test]
fn a_plist_that_azdrive_did_not_write_is_left_alone_on_a_mac() {
    let mut w = mac("hook-mac-foreign");
    fs::create_dir_all(at(&w, "/Users/tester/Library/LaunchAgents")).unwrap();
    fs::write(at(&w, AGENT), "<plist>mine</plist>\n").unwrap();
    let out = install(&mut w, &["--yes"]);
    assert_eq!(out.code, 73, "{}", out.stderr);
    assert_eq!(read(&w, AGENT), "<plist>mine</plist>\n");
    assert!(runs(&w).is_empty(), "nothing is loaded when a file is somebody else's: {:?}", runs(&w));
}

#[test]
fn status_and_uninstall_know_the_launchd_hooks() {
    let mut w = mac("hook-mac-status");
    assert_eq!(install(&mut w, &["--yes", "--at", "02:30"]).code, 0);
    w.program(
        "launchctl",
        status_text("io.azul.azdrive.nightly = {\n\tstate = not running\n\truns = 3\n\tlast exit code = 0\n\tpath = x\n}\n"),
    );
    let out = w.run(&["hook", "status"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(
        text.contains("nightly: launchd (user scope), loaded, not running\n  schedule: Hour=2 Minute=30\n  last exit code: 0, 3 runs since it was loaded\n"),
        "{text}"
    );
    assert!(text.contains(&format!("  file: {AGENT}\n")), "{text}");
    let json = w.run(&["hook", "status", "nightly", "--json"], b"").json_lines();
    assert_eq!((json[0]["scheduler"].as_str(), json[0]["details"]["state"].as_str()), (Some("launchd"), Some("not running")));

    let before = runs(&w).len();
    let dry = w.run(&["hook", "uninstall", "nightly"], b"");
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    let text = dry.out();
    assert!(text.contains("run        launchctl bootout gui/501/io.azul.azdrive.nightly\n"), "{text}");
    assert!(text.contains(&format!("remove     {AGENT}\n")), "{text}");
    assert!(!text.contains("daemon-reload"), "{text}");
    assert!(at(&w, AGENT).is_file());

    let out = w.run(&["hook", "uninstall", "nightly", "--yes"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(!at(&w, AGENT).exists());
    assert!(!at(&w, "/Users/tester/.config/azdrive/jobs/nightly.job").exists());
    assert_eq!(&runs(&w)[before..], ["launchctl bootout gui/501/io.azul.azdrive.nightly"]);
    let again = w.run(&["hook", "status"], b"");
    assert!(again.out().contains("no hook is installed here"), "{}", again.out());
}

#[test]
fn print_shows_the_plist_for_launchd_with_a_domain_that_is_a_shell_word() {
    let mut w = mac("hook-mac-print");
    let out = w.run(&["hook", "print", "nightly", "--scheduler", "launchd", "--user", "--", "backup", "db", "sqlite", "/x.db"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("### /Users/tester/Library/LaunchAgents/io.azul.azdrive.nightly.plist\n<?xml"), "{text}");
    assert!(text.contains("### run: launchctl bootstrap gui/$(id -u) /Users/tester/Library/LaunchAgents/io.azul.azdrive.nightly.plist"), "{text}");
    assert!(runs(&w).is_empty(), "print starts nothing: {:?}", runs(&w));
}
