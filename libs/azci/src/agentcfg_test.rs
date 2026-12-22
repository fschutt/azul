use super::*;
use crate::scratch::Scratch;

const HOUR_MS: u64 = 3_600_000;

fn applied(text: &str) -> (Config, Vec<String>) {
    let mut config = Config::default();
    let notes = config.apply(text, "ci.toml");
    (config, notes)
}

#[test]
fn the_defaults_wake_a_session_three_times_look_every_ten_minutes_and_keep_nothing_warm() {
    let config = Config::default();
    assert_eq!(config, DEFAULTS.clone());
    assert_eq!(config.max_resumes, 3);
    assert_eq!(config.check_every, Some(Duration::from_secs(600)));
    assert_eq!(config.keepalive_every, None, "a keepalive costs tokens: off unless asked for");
    assert_eq!(config.job_timeout, None);
    assert_eq!(config.wake_after, None);
    assert_eq!(config.cache_ttl, CACHE_5M);
    assert_eq!((config.read_price, config.write_price), (None, None), "no price is built in");
    assert_eq!(config.max_wakes_per_hour, 6);
    assert_eq!(config.watch_looks_per_hour, 120, "the looks of all the watches of GitHub runs in an hour");
    assert_eq!(config.on_lost, OnLost::Resume);
}

#[test]
fn a_table_sets_the_values_and_a_time_is_a_text_with_a_unit_or_seconds() {
    let (config, notes) = applied(
        "[agent]\njob_timeout = \"2h\"\nmax_resumes = 5\nwake_after = 5400\ncheck_every = \"15m\"\nkeepalive_every = \"55m\"\ncache_ttl = \"1h\"\nread_price = 0.1\nwrite_price = 2\nquiet_hours = \"22:00-07:00\"\nmax_wakes_per_hour = 10\non_lost = \"notify\"\n",
    );
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(config.job_timeout, Some(Duration::from_secs(7200)));
    assert_eq!(config.max_resumes, 5);
    assert_eq!(config.wake_after, Some(Duration::from_secs(5400)));
    assert_eq!(config.check_every, Some(Duration::from_secs(900)));
    assert_eq!(config.keepalive_every, Some(Duration::from_secs(3300)));
    assert_eq!(config.cache_ttl, CACHE_1H);
    assert_eq!((config.read_price, config.write_price), (Some(0.1), Some(2.0)), "an integer price is a price");
    assert_eq!(config.quiet, Some(Quiet { from: 22 * 60, to: 7 * 60 }));
    assert_eq!(config.max_wakes_per_hour, 10);
    assert_eq!(config.on_lost, OnLost::Notify);
}

#[test]
fn a_value_out_of_range_is_brought_into_it_and_said_one_line_each() {
    let (config, notes) = applied("[agent]\nmax_resumes = 500\nmax_wakes_per_hour = 0\ncheck_every = \"5s\"\njob_timeout = \"9999h\"\nkeepalive_every = \"10s\"\n");
    assert_eq!(config.max_resumes, MOST_RESUMES);
    assert_eq!(config.max_wakes_per_hour, 1);
    assert_eq!(config.check_every, Some(Duration::from_secs(LEAST_CHECK_S)));
    assert_eq!(config.job_timeout, Some(Duration::from_secs(MOST_TIME_S)));
    assert_eq!(config.keepalive_every, Some(Duration::from_secs(LEAST_KEEPALIVE_S)));
    assert_eq!(notes.len(), 5, "{notes:?}");
    assert!(notes.iter().all(|n| n.starts_with("ci.toml: [agent] ")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("max_resumes = 500 is out of range (1 to 20), it is taken as 20")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("check_every: 5s is out of range (60 s to 86400 s), it is taken as 60 s")), "{notes:?}");
}

#[test]
fn zero_turns_a_time_off_and_a_wrong_value_is_said_and_leaves_the_old_one() {
    let (config, notes) = applied("[agent]\ncheck_every = 0\nwake_after = \"soon\"\nread_price = -1\nwrite_price = \"much\"\nquiet_hours = \"22:00-22:00\"\non_lost = \"sleep\"\ncache_ttl = \"10m\"\nmax_resumes = \"many\"\nbogus = 1\n");
    assert_eq!(config.check_every, None, "0 is off");
    assert_eq!(config.wake_after, None);
    assert_eq!((config.read_price, config.write_price), (None, None));
    assert_eq!(config.quiet, None);
    assert_eq!(config.on_lost, OnLost::Resume);
    assert_eq!(config.cache_ttl, CACHE_5M, "only 5m and 1h are cache times");
    assert_eq!(config.max_resumes, 3);
    assert_eq!(notes.len(), 8, "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("wake_after: \"soon\" is not a time")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("bogus is not a key of azci")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("cache_ttl = 10m is neither 5m nor 1h")), "{notes:?}");
}

#[test]
fn a_file_that_is_no_toml_is_said_and_changes_the_wake_alone_and_a_file_without_the_table_is_silent() {
    let (config, notes) = applied("[agent\nmax_resumes = 9");
    // what the file sets is not known, so nobody is woken; every other value is the default
    assert_eq!(config.resume, Resume::Nobody);
    assert_eq!(Config { resume: Resume::Claude, resume_fault: None, ..config }, Config::default());
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("ci.toml: "), "{notes:?}");
    let (config, notes) = applied("[metrics]\noff = true\n[lan]\noff = true\n");
    assert_eq!((config, notes), (Config::default(), Vec::new()));
}

#[test]
fn only_the_file_of_the_azci_folder_is_read() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("agentcfg-{}-{}", std::process::id(), crate::clock::now_ms())));
    std::fs::create_dir_all(root.join("work/.azlin")).unwrap();
    std::fs::write(root.join("ci.toml"), "[agent]\nmax_resumes = 7\n").unwrap();
    // what a repository says is not read: it must not start sessions or spend tokens here
    std::fs::write(root.join("work/.azlin/ci.toml"), "[agent]\nmax_resumes = 20\nkeepalive_every = \"1m\"\n").unwrap();
    let (config, notes) = Config::load(&root);
    assert_eq!(config.max_resumes, 7);
    assert_eq!(config.keepalive_every, None);
    assert!(notes.is_empty());
    let (empty, _) = Config::load(&root.join("nowhere"));
    assert_eq!(empty, Config::default(), "no file: the defaults");
}

#[test]
fn a_time_is_seconds_minutes_or_hours_zero_is_off_and_a_bad_text_is_refused() {
    assert_eq!(time_value("x", "90", 1, 100).unwrap(), (90, None));
    assert_eq!(time_value("x", "90s", 1, 100).unwrap(), (90, None));
    assert_eq!(time_value("x", "2m", 1, 1000).unwrap(), (120, None));
    assert_eq!(time_value("x", "1h", 1, 10_000).unwrap(), (3600, None));
    assert_eq!(time_value("x", "0", 60, 100).unwrap(), (0, None));
    assert_eq!(time_value("x", "0m", 60, 100).unwrap(), (0, None));
    let (used, note) = time_value("--wake-after", "1h", 1, 600).unwrap();
    assert_eq!(used, 600);
    assert!(note.unwrap().starts_with("--wake-after: 1h is out of range"));
    for bad in ["", "m", "-5", "1.5h", "5d", "soon", "10 m"] {
        assert!(time_value("x", bad, 1, 100).unwrap_err().contains("is not a time"), "{bad:?}");
    }
    assert_eq!(count_value("n", 5, 1, 20), (5, None));
    assert_eq!(count_value("n", -3, 1, 20).0, 1);
    assert_eq!(show_seconds(90), "90s");
    assert_eq!(show_seconds(600), "10m");
    assert_eq!(show_seconds(7200), "2h");
    assert_eq!(show_seconds(0), "0s");
}

#[test]
fn quiet_hours_are_a_span_of_utc_that_may_cross_midnight() {
    assert_eq!(Quiet::parse("22:00-07:00"), Some(Quiet { from: 1320, to: 420 }));
    assert_eq!(Quiet::parse(" 08:30 - 09:15 "), Some(Quiet { from: 510, to: 555 }));
    for bad in ["", "22:00", "22-07", "25:00-07:00", "22:60-07:00", "07:00-07:00", "a-b"] {
        assert_eq!(Quiet::parse(bad), None, "{bad:?}");
    }
    let night = Quiet::parse("22:00-07:00").unwrap();
    assert!(night.holds(23 * HOUR_MS));
    assert!(night.holds(0));
    assert!(night.holds(6 * HOUR_MS + 59 * 60_000));
    assert!(!night.holds(7 * HOUR_MS));
    assert!(!night.holds(12 * HOUR_MS));
    assert!(!night.holds(21 * HOUR_MS + 59 * 60_000));
    assert!(night.holds(22 * HOUR_MS));
    assert!(night.holds(5 * 24 * HOUR_MS + 23 * HOUR_MS), "the day does not matter");
    let office = Quiet::parse("09:00-17:00").unwrap();
    assert!(office.holds(9 * HOUR_MS) && office.holds(16 * HOUR_MS) && !office.holds(17 * HOUR_MS) && !office.holds(8 * HOUR_MS));
    assert_eq!(night.text(), "22:00-07:00 UTC");
}

#[test]
fn the_break_even_is_the_reads_of_the_waiting_against_the_one_write_of_a_lapse() {
    // (wait, every, read, write, reads, pays); the prices are the numbers of the test, nothing is built in
    let table: [(u64, u64, f64, f64, u64, bool); 7] = [
        // 1 hour cache, a keepalive every 55 min, a wait of 4 hours: 5 reads of 0.1 against a write of 2
        (4 * 3600, 55 * 60, 0.1, 2.0, 5, true),
        // 5 minute cache, a keepalive every 4 minutes for 4 hours: 60 reads against a write of 1.25
        (4 * 3600, 4 * 60, 0.1, 1.25, 60, false),
        // a short wait: one read at the end, nothing to keep warm
        (600, 55 * 60, 0.1, 2.0, 1, true),
        // reads as dear as the write: never pays
        (3 * 3600, 55 * 60, 2.0, 2.0, 4, false),
        // a wait of exactly one interval
        (55 * 60, 55 * 60, 0.1, 2.0, 1, true),
        // one second over: a second read
        (55 * 60 + 1, 55 * 60, 0.1, 2.0, 2, true),
        // a wait of a day
        (24 * 3600, 55 * 60, 0.1, 2.0, 27, false),
    ];
    for (wait, every, read, write, reads, pays) in table {
        let b = break_even(Duration::from_secs(wait), Duration::from_secs(every), read, write);
        assert_eq!(b.reads, reads, "wait {wait} every {every}");
        assert!((b.cost - reads as f64 * read).abs() < 1e-9);
        assert_eq!(b.pays(), pays, "wait {wait} every {every} read {read} write {write}: cost {}", b.cost);
    }
    // an interval of 0 does not divide by 0
    assert_eq!(break_even(Duration::from_secs(10), Duration::ZERO, 1.0, 100.0).reads, 10);
}

fn keepalive_config(ttl: Duration, prices: Option<(f64, f64)>) -> Config {
    Config { cache_ttl: ttl, read_price: prices.map(|p| p.0), write_price: prices.map(|p| p.1), ..Config::default() }
}

#[test]
fn a_keepalive_is_refused_unless_it_pays_and_forcing_it_says_so() {
    let hour = Duration::from_secs(3600);
    let every = Duration::from_secs(55 * 60);
    let long = Some(Duration::from_secs(4 * 3600));
    // pays: 5 reads of 0.1 against a write of 2
    let line = keepalive_check(&keepalive_config(hour, Some((0.1, 2.0))), every, long, false).unwrap();
    assert!(line.starts_with("keepalive: 5 cache reads of 0.1 each, 0.5, against one write of 2 when it lapses: it pays"), "{line}");
    // the 5 minute cache: refused, and only a force does it, with a warning
    let five = keepalive_config(CACHE_5M, Some((0.1, 100.0)));
    let why = keepalive_check(&five, Duration::from_secs(240), long, false).unwrap_err();
    assert!(why.contains("the cache time is 5m") && why.contains("--force-keepalive"), "{why}");
    let forced = keepalive_check(&five, Duration::from_secs(240), long, true).unwrap();
    assert!(forced.starts_with("WARNING keepalive done only because of --force-keepalive"), "{forced}");
    // an interval at or above the cache time cannot work, forced or not
    let lapse = keepalive_check(&keepalive_config(hour, Some((0.1, 2.0))), hour, long, true).unwrap_err();
    assert!(lapse.contains("after the cache of 1h has lapsed") && lapse.contains("48m"), "{lapse}");
    // it does not pay: refused, and forced with the warning that has the numbers
    let dear = keepalive_config(hour, Some((2.0, 2.0)));
    let why = keepalive_check(&dear, every, long, false).unwrap_err();
    assert!(why.contains("it does NOT pay") && why.contains("--force-keepalive"), "{why}");
    let forced = keepalive_check(&dear, every, long, true).unwrap();
    assert!(forced.starts_with("WARNING") && forced.contains("it does NOT pay"), "{forced}");
}

#[test]
fn without_prices_or_a_known_wait_the_break_even_cannot_be_computed_and_nothing_is_assumed() {
    let hour = Duration::from_secs(3600);
    let every = Duration::from_secs(55 * 60);
    let no_prices = keepalive_config(hour, None);
    let why = keepalive_check(&no_prices, every, Some(hour), false).unwrap_err();
    assert!(why.contains("read_price and write_price") && why.contains("not built in"), "{why}");
    assert!(keepalive_check(&no_prices, every, Some(hour), true).unwrap().starts_with("WARNING"));
    let priced = keepalive_config(hour, Some((0.1, 2.0)));
    let why = keepalive_check(&priced, every, None, false).unwrap_err();
    assert!(why.contains("--wake-after or --job-timeout"), "{why}");
    assert!(keepalive_check(&priced, every, None, true).unwrap().starts_with("WARNING"));
}

#[test]
fn the_looks_of_the_watches_are_set_by_a_whole_number_and_kept_in_range() {
    let (config, notes) = applied("[agent]\nwatch_looks_per_hour = 40\n");
    assert_eq!((config.watch_looks_per_hour, notes.len()), (40, 0));
    let (config, notes) = applied("[agent]\nwatch_looks_per_hour = 100000\n");
    assert_eq!(config.watch_looks_per_hour, MOST_WATCH_LOOKS_PER_HOUR);
    assert!(notes.iter().any(|n| n.contains("watch_looks_per_hour = 100000 is out of range (1 to 600), it is taken as 600")), "{notes:?}");
    let (config, notes) = applied("[agent]\nwatch_looks_per_hour = 0\n");
    assert_eq!(config.watch_looks_per_hour, 1);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let (config, notes) = applied("[agent]\nwatch_looks_per_hour = \"many\"\n");
    assert_eq!(config.watch_looks_per_hour, DEFAULT_WATCH_LOOKS_PER_HOUR);
    assert!(notes.iter().any(|n| n.contains("watch_looks_per_hour is not a whole number")), "{notes:?}");
}

#[test]
fn the_description_has_one_line_for_every_key() {
    let lines = Config::default().describe();
    assert_eq!(lines.len(), KEYS.len());
    for key in KEYS {
        assert!(lines.iter().any(|l| l.starts_with(&format!("{key} = "))), "{key}");
    }
    assert!(lines.contains(&"check_every = 10m".to_string()));
    assert!(lines.contains(&"keepalive_every = off".to_string()));
    assert!(lines.contains(&"read_price = not set".to_string()));
    let (config, _) = applied("[agent]\nread_price = 0.1\nquiet_hours = \"22:00-07:00\"\n");
    let lines = config.describe();
    assert!(lines.contains(&"read_price = 0.1".to_string()) && lines.contains(&"quiet_hours = 22:00-07:00 UTC".to_string()), "{lines:?}");
}

#[test]
fn a_session_is_woken_by_claude_unless_the_table_names_a_command() {
    let of = Config::default();
    assert_eq!((of.resume, of.resume_command, of.resume_run), (Resume::Claude, Vec::new(), None));
    let (config, notes) = applied("[agent]\nresume-command = [\"agent\", \"send\", \"{run}\", \"--say={text}\"]\nresume-run = \"run-7.a_b\"\n");
    assert_eq!((config.resume, config.resume_run.as_deref(), notes.len()), (Resume::Command, Some("run-7.a_b"), 0), "{notes:?}");
    assert_eq!(config.resume_command, ["agent", "send", "{run}", "--say={text}"]);
    let lines = config.describe();
    assert!(lines.contains(&"resume = command".to_string()) && lines.contains(&"resume-run = run-7.a_b".to_string()), "{lines:?}");
    assert!(lines.contains(&r#"resume-command = ["agent", "send", "{run}", "--say={text}"]"#.to_string()), "{lines:?}");
    assert!(Config::default().describe().contains(&"resume-command = not set".to_string()));
    // claude said in words is claude; with a command beside it the command is taken, and one line says so
    assert_eq!(applied("[agent]\nresume = \"claude\"\n").1, Vec::<String>::new());
    let (config, notes) = applied("[agent]\nresume = \"claude\"\nresume-command = [\"a\", \"{run}\", \"{text}\"]\n");
    assert_eq!((config.resume, notes.len()), (Resume::Command, 1), "{notes:?}");
    // a word that is not claude wakes nobody, and one line says what to write
    let (config, notes) = applied("[agent]\nresume = \"codex\"\nresume-run = \"a b\"\n");
    assert_eq!((config.resume, config.resume_run), (Resume::Nobody, None));
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("resume is \"claude\"; another program is named by resume-command"), "{notes:?}");
    assert!(notes[1].contains("resume-run is the name of a run"), "{notes:?}");
    assert_eq!(applied("[agent]\nresume = 3\n").1.len(), 1);
}

#[test]
fn a_command_that_wakes_a_run_has_a_program_and_each_placeholder_once() {
    for bad in [
        "\"agent send\"",
        "[]",
        "[\"\", \"{run}\", \"{text}\"]",
        "[\"{run}\", \"{text}\"]",
        "[\"./wake\", \"{run}\", \"{text}\"]",
        "[\"tools/wake\", \"{run}\", \"{text}\"]",
        "[\"agent\", 3, \"{run}\", \"{text}\"]",
        "[\"agent\", \"{run}\"]",
        "[\"agent\", \"{text}\"]",
        "[\"agent\", \"{run}\", \"{run}\", \"{text}\"]",
        "[\"agent\", \"{run}\", \"{text}{text}\"]",
        "[\"agent\", \"a\\nb\", \"{run}\", \"{text}\"]",
    ] {
        let (config, notes) = applied(&format!("[agent]\nresume-command = {bad}\n"));
        assert_eq!((config.resume, config.resume_command.len(), notes.len()), (Resume::Nobody, 0, 1), "{bad}: {notes:?}");
    }
    let words = |n: usize| format!("[agent]\nresume-command = [\"agent\", \"{{run}}\", \"{{text}}\"{}]\n", ", \"x\"".repeat(n));
    assert_eq!(applied(&words(MOST_COMMAND_WORDS - 3)).0.resume, Resume::Command);
    assert_eq!(applied(&words(MOST_COMMAND_WORDS - 2)).0.resume, Resume::Nobody);
}

#[test]
fn the_name_and_the_text_are_put_in_once_and_not_looked_at_again() {
    let words: Vec<String> = ["agent", "send", "{run}", "--say={text}"].map(str::to_string).to_vec();
    assert_eq!(fill_command(&words, "run-7", "a {run} and a {text}"), ["send", "run-7", "--say=a {run} and a {text}"]);
    let one: Vec<String> = ["agent", "{text} for {run}"].map(str::to_string).to_vec();
    assert_eq!(fill_command(&one, "run-7", "done, {run}"), ["done, {run} for run-7"]);
}

#[test]
fn a_name_of_a_run_is_what_a_command_may_be_given_as_one_word() {
    let longest = "x".repeat(MOST_RUN_BYTES);
    for good in ["a", "run-7", "run_7.a", "7", "a.b-c_d", longest.as_str()] {
        assert!(valid_run(good), "{good:?}");
    }
    let long = "x".repeat(MOST_RUN_BYTES + 1);
    for bad in ["", "-a", "--budget", "a b", "a;b", "a\nb", "a/b", "a\\b", "$(id)", "`id`", "a'b", "a\"b", "\u{e4}", long.as_str()] {
        assert!(!valid_run(bad), "{bad:?}");
    }
}

#[test]
fn a_wake_that_is_set_and_cannot_be_used_wakes_nobody_and_never_claude() {
    let good = "resume-command = [\"agent\", \"{run}\", \"{text}\"]";
    for (what, text) in [
        ("an unknown word", "[agent]\nresume = \"codex\"\n".to_string()),
        ("no text", "[agent]\nresume = 3\n".to_string()),
        ("an unknown word beside a good command", format!("[agent]\nresume = \"codex\"\n{good}\n")),
        ("a command that is wrong", "[agent]\nresume-command = [\"agent\"]\n".to_string()),
        ("claude said, and a command that is wrong", "[agent]\nresume = \"claude\"\nresume-command = \"agent\"\n".to_string()),
        ("the key with a mistake", "[agent]\nresume_command = [\"agent\", \"{run}\", \"{text}\"]\n".to_string()),
        ("a key with a mistake beside a good command", format!("[agent]\n{good}\nresume_limit = 1\n")),
        ("a run and nothing that wakes it", "[agent]\nresume-run = \"run-7\"\n".to_string()),
        ("a table that is none", "agent = \"claude\"\n".to_string()),
        ("a file that is no TOML", "[agent]\nresume-command = [\"agent\", \n".to_string()),
    ] {
        let (config, notes) = applied(&text);
        assert_eq!((config.resume, config.resume_command.len()), (Resume::Nobody, 0), "{what}");
        let why = config.resume_fault.clone().unwrap_or_else(|| panic!("{what}: no reason"));
        assert!(!why.is_empty() && !why.contains('\n') && !notes.is_empty(), "{what}: {why:?} {notes:?}");
        assert!(config.describe().contains(&format!("resume = nobody ({why})")), "{what}");
    }
    // nothing is set, or claude is: claude. Another key that is unknown is said and changes nothing here
    for text in ["", "[agent]\n", "[jobs]\nmax_mb = 1\n", "[agent]\nresume = \"claude\"\n", "[agent]\nresume = \"claude\"\nresume-run = \"run-7\"\n"] {
        let (config, notes) = applied(text);
        assert_eq!((config.resume, config.resume_fault, notes.len()), (Resume::Claude, None, 0), "{text:?}: {notes:?}");
    }
    let (config, notes) = applied("[agent]\nmax_resume = 2\n");
    assert_eq!((config.resume, notes.len()), (Resume::Claude, 1), "{notes:?}");
    assert!(notes[0].contains("max_resume is not a key of azci"), "{notes:?}");
}

#[test]
fn a_program_that_is_not_found_and_a_file_that_cannot_be_read_wake_nobody() {
    let scratch = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("agentcfg-program-{}-{}", std::process::id(), crate::clock::now_ms())));
    std::fs::create_dir_all(&*scratch).unwrap();
    let file = scratch.join("ci.toml");
    assert_eq!(Config::load(&scratch).0.resume, Resume::Claude, "no file: nothing is set");
    let line = |program: &str| format!("[agent]\nresume-command = [{program:?}, \"{{run}}\", \"{{text}}\"]\n");
    let there = std::env::current_exe().unwrap().display().to_string();
    std::fs::write(&file, line(&there)).unwrap();
    let (config, notes) = Config::load(&scratch);
    assert_eq!((config.resume, config.resume_command.first(), notes.len()), (Resume::Command, Some(&there), 0), "{notes:?}");
    let gone = scratch.join("gone").display().to_string();
    for missing in ["azci-no-program-of-this-name", gone.as_str()] {
        std::fs::write(&file, line(missing)).unwrap();
        let (config, notes) = Config::load(&scratch);
        assert_eq!((config.resume, config.resume_command.len()), (Resume::Nobody, 0), "{missing}");
        assert!(config.resume_fault.unwrap().contains(missing) && notes.iter().any(|n| n.contains("is not found")), "{notes:?}");
    }
    // a folder in the place of the file is there and cannot be read
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let (config, notes) = Config::load(&scratch);
    assert_eq!((config.resume, notes.len()), (Resume::Nobody, 1), "{notes:?}");
    std::fs::remove_dir(&file).unwrap();
    // so is a link to a file that is gone: somebody has set something
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scratch.join("elsewhere.toml"), &file).unwrap();
        assert_eq!(Config::load(&scratch).0.resume, Resume::Nobody);
    }
}
