//! The upgrade card: versions, the release answer, the conditional request, offline, the notes
//! rule, what the server says, and the card's lines.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use crate::{
    checks::Level,
    cloudflare::Endpoints,
    known::{Read, Why},
    limits::Limits,
    stalwart_approved::Approved,
    stalwart_holes::{Hole, Severity},
    stalwart_plan::Release,
    upgrade::{
        card, due, facts_script, notes_say_read_first, parse_facts, parse_not_after, parse_version, refresh, security_line, Freshness, Newest, Refresh, RefreshState, ReleaseCache, Restart, ServerFacts, Updates, UpgradeCard, UpgradeState, Version,
        ASK_EVERY_SECS, RELEASES_API,
    },
};

const NOW: i64 = 1_796_817_600; // 2026-12-09 12:00 UTC

fn v(major: u32, minor: u32, patch: u32) -> Version {
    Version { major, minor, patch }
}

type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Stub {
        Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn release(tag: &str, body: &str) -> Value {
    json!({
        "tag_name": tag,
        "published_at": "2026-12-05T10:11:12Z",
        "html_url": format!("https://github.com/stalwartlabs/stalwart/releases/tag/{tag}"),
        "body": body,
        "draft": false,
        "prerelease": false
    })
}

fn ok(value: &Value, etag: Option<&str>) -> Result<HttpReply, String> {
    let headers = etag.map(|e| vec![("ETag".to_string(), e.to_string())]).unwrap_or_default();
    Ok(HttpReply { status: 200, headers, body: value.to_string().into_bytes() })
}

fn ask(stub: &Stub, previous: Option<&ReleaseCache>) -> Refresh {
    refresh(stub, &Endpoints::production(), RELEASES_API, previous, NOW, &Limits::default())
}

#[test]
fn a_version_is_the_first_three_numbers_in_a_text() {
    assert_eq!(parse_version("v1.2.4"), Some(v(1, 2, 4)));
    assert_eq!(parse_version("stalwart 1.2.4"), Some(v(1, 2, 4)));
    assert_eq!(parse_version("stalwart-mail 0.12.4 (rev abc1234)"), Some(v(0, 12, 4)));
    assert_eq!(parse_version("azdrive 0.3.1-beta.2"), Some(v(0, 3, 1)));
    assert_eq!(parse_version("2.0"), None);
    assert_eq!(parse_version("no version here"), None);
    assert_eq!(parse_version("1.2.99999999"), None, "a number of five digits is no version number");
    assert_eq!(parse_version(""), None);
    assert!(v(1, 2, 4) < v(1, 2, 5) && v(1, 10, 0) > v(1, 9, 9) && v(2, 0, 0) > v(1, 99, 99));
    assert_eq!(v(1, 2, 4).to_string(), "1.2.4");
}

#[test]
fn the_notes_say_read_first_for_a_heading_or_a_word() {
    assert!(notes_say_read_first("## Upgrade instructions\nrun this"));
    assert!(notes_say_read_first("Intro\n# upgrade instructions"));
    assert!(notes_say_read_first("This release has a BREAKING change."));
    assert!(notes_say_read_first("A data migration runs at the first start."));
    assert!(!notes_say_read_first("Fixes a typo. See upgrade instructions in the docs."), "the words in a sentence are no heading");
    assert!(!notes_say_read_first("Bug fixes and small improvements."));
    assert!(!notes_say_read_first(""));
}

#[test]
fn the_newest_release_is_read_with_its_date_its_notes_page_and_its_etag() {
    let stub = Stub::new(|_| ok(&release("v1.2.5", "Small fixes."), Some("W/\"abc\"")));
    let got = ask(&stub, None);
    assert_eq!(got.state, RefreshState::Fresh);
    let newest = got.cache.newest.clone().unwrap();
    assert_eq!(newest.version, v(1, 2, 5));
    assert_eq!(newest.tag, "v1.2.5");
    assert_eq!(newest.published.as_deref(), Some("2026-12-05"));
    assert_eq!(newest.notes_url, "https://github.com/stalwartlabs/stalwart/releases/tag/v1.2.5");
    assert!(!newest.notes_first);
    assert_eq!(got.cache.etag.as_deref(), Some("W/\"abc\""));
    assert_eq!(got.cache.checked_at, NOW);
    let calls = stub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].url, RELEASES_API);
    assert!(calls[0].headers.iter().any(|(k, _)| k == "User-Agent"));
    assert!(!calls[0].headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")), "nothing about the user is sent");
    assert!(!calls[0].headers.iter().any(|(k, _)| k == "If-None-Match"), "no earlier answer: no condition");
}

#[test]
fn a_repeat_sends_the_etag_and_a_304_keeps_the_answer() {
    let stub = Stub::new(|call| {
        if call.headers.iter().any(|(k, v)| k == "If-None-Match" && v == "W/\"abc\"") {
            Ok(HttpReply { status: 304, headers: Vec::new(), body: Vec::new() })
        } else {
            ok(&release("v1.2.5", "x"), Some("W/\"abc\""))
        }
    });
    let first = ask(&stub, None);
    let again = refresh(&stub, &Endpoints::production(), RELEASES_API, Some(&first.cache), NOW + 3600, &Limits::default());
    assert_eq!(again.state, RefreshState::Unchanged);
    assert_eq!(again.cache.newest, first.cache.newest);
    assert_eq!(again.cache.etag, first.cache.etag);
    assert_eq!(again.cache.checked_at, NOW + 3600, "it was asked, so it was checked");
}

#[test]
fn a_304_with_no_earlier_answer_is_offline_not_a_crash() {
    let stub = Stub::new(|_| Ok(HttpReply { status: 304, headers: Vec::new(), body: Vec::new() }));
    let got = ask(&stub, None);
    assert!(matches!(got.state, RefreshState::Offline(_)));
    assert_eq!(got.cache, ReleaseCache::default());
}

#[test]
fn offline_keeps_the_last_answer_and_says_so_without_an_error() {
    let ok_stub = Stub::new(|_| ok(&release("v1.2.5", "x"), Some("e1")));
    let first = ask(&ok_stub, None);
    for failing in [
        Stub::new(|_| Err("no network".to_string())),
        Stub::new(|_| Ok(HttpReply { status: 403, headers: Vec::new(), body: b"rate limit".to_vec() })),
        Stub::new(|_| Ok(HttpReply { status: 429, headers: Vec::new(), body: Vec::new() })),
        Stub::new(|_| Ok(HttpReply { status: 500, headers: Vec::new(), body: Vec::new() })),
        Stub::new(|_| Ok(HttpReply { status: 200, headers: Vec::new(), body: b"<html>".to_vec() })),
    ] {
        let got = ask(&failing, Some(&first.cache));
        assert!(matches!(got.state, RefreshState::Offline(_)), "{:?}", got.state);
        assert_eq!(got.cache, first.cache, "the last answer stays, with its own date");
    }
    let RefreshState::Offline(why) = ask(&Stub::new(|_| Err("x".into())), None).state else { panic!() };
    assert_eq!(why.key, "azworkspace-upgrade-offline");
    assert!(why.args.is_empty(), "the transport's text is not shown");
}

#[test]
fn a_draft_a_pre_release_a_strange_tag_and_a_foreign_notes_page_are_handled() {
    let mut draft = release("v1.2.5", "x");
    draft["draft"] = json!(true);
    assert!(matches!(ask(&Stub::new(move |_| ok(&draft, None)), None).state, RefreshState::Offline(_)));
    let mut pre = release("v1.3.0", "x");
    pre["prerelease"] = json!(true);
    assert!(matches!(ask(&Stub::new(move |_| ok(&pre, None)), None).state, RefreshState::Offline(_)));
    for tag in ["v1.2.5/../../x", "no-version", "v1.2.5 && rm", "1.2"] {
        let value = release(tag, "x");
        let got = ask(&Stub::new(move |_| ok(&value, None)), None);
        assert!(matches!(got.state, RefreshState::Offline(_)), "{tag}");
        assert!(got.cache.newest.is_none());
    }
    let mut foreign = release("v1.2.5", "x");
    foreign["html_url"] = json!("https://evil.example/phish");
    let got = ask(&Stub::new(move |_| ok(&foreign, None)), None);
    assert_eq!(got.cache.newest.unwrap().notes_url, "https://github.com/stalwartlabs/stalwart/releases/tag/v1.2.5", "a page of another host is never linked");
}

#[test]
fn production_asks_https_only() {
    let stub = Stub::new(|_| ok(&release("v1.2.5", "x"), None));
    let got = refresh(&stub, &Endpoints::production(), "http://127.0.0.1:9/releases/latest", None, NOW, &Limits::default());
    assert!(matches!(got.state, RefreshState::Offline(_)));
    assert!(stub.calls().is_empty());
    let got = refresh(&stub, &Endpoints::local("http://127.0.0.1:9"), "http://127.0.0.1:9/releases/latest", None, NOW, &Limits::default());
    assert_eq!(got.state, RefreshState::Fresh);
}

#[test]
fn the_page_asks_when_it_opens_and_then_every_six_hours() {
    assert!(due(None, NOW, false));
    let cache = ReleaseCache { etag: None, checked_at: NOW, newest: None };
    assert!(due(Some(&cache), NOW + 60, true), "the page was just opened");
    assert!(!due(Some(&cache), NOW + ASK_EVERY_SECS - 1, false));
    assert!(due(Some(&cache), NOW + ASK_EVERY_SECS, false));
}

#[test]
fn the_script_that_reads_the_server_changes_nothing_and_refuses_a_hostile_host() {
    let script = facts_script("mail.example.org").unwrap();
    assert!(script.contains("-servername mail.example.org"));
    assert!(script.contains("apt list --upgradable"));
    assert!(script.contains("/usr/local/bin/azdrive version") && !script.contains("azlin-deliver"), "one program, asked with `azdrive version`");
    for forbidden in ["rm ", "apt-get install", "apt-get upgrade", "systemctl", "> /", "tee "] {
        assert!(!script.contains(forbidden), "{forbidden}");
    }
    for bad in ["", "a;b", "$(reboot)", "mail.example.org; id", "a b", "x`y`", "../x"] {
        assert_eq!(facts_script(bad), None, "{bad:?}");
    }
}

#[test]
fn what_the_server_printed_is_read_and_what_it_could_not_say_is_not_known() {
    let out = "AZ-SAID stalwart stalwart 1.2.4\nAZ-CODE stalwart 0\nAZ-SAID azdrive azdrive 0.2.0\nAZ-CODE azdrive 0\nAZ-SAID updates 12\nAZ-SAID updates 3\nAZ-CODE updates 0\n\
               AZ-SAID restart needed\nAZ-CODE restart 0\nAZ-SAID certificate notAfter=Mar  9 10:00:00 2027 GMT\nAZ-CODE certificate 0\n";
    let facts = parse_facts(out);
    assert_eq!(facts.stalwart, Read::Known(v(1, 2, 4)));
    assert_eq!(facts.drive, Read::Known(v(0, 2, 0)));
    assert_eq!(parse_facts("AZ-CODE azdrive 44\n").drive, Read::NotThere, "a program that is not there");
    assert_eq!(facts.updates, Read::Known(Updates { total: 12, security: 3 }));
    assert_eq!(facts.restart, Read::Known(Restart::Needed));
    assert_eq!(facts.cert_end, Read::Known(1_804_586_400));
    let none = parse_facts("AZ-CODE stalwart 1\nAZ-SAID updates 0\nAZ-CODE updates 100\nAZ-SAID certificate noise\nAZ-CODE certificate 0\nrandom noise\n");
    let not_known = |code| Why::Ended { code };
    assert_eq!(none.stalwart, Read::NotKnown(not_known(1)));
    assert_eq!(none.updates, Read::NotKnown(not_known(100)), "apt failed: the 0 it printed says nothing");
    assert_eq!((none.restart, none.cert_end), (Read::NotKnown(Why::NoAnswer), Read::NotKnown(Why::Unreadable)));
}

/// Runs the script in a real shell with a stand-in for `apt`.
#[test]
#[cfg(unix)]
fn an_apt_that_fails_never_says_that_the_system_is_up_to_date() {
    let dir = azul_storage::testing::TempDir::new("upgrade-facts");
    let lists = dir.path().join("lists");
    std::fs::create_dir_all(&lists).unwrap();
    let program = |name: &str, text: &str| {
        std::fs::write(dir.path().join(name), format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(dir.path().join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    };
    let ask = || {
        let script = facts_script("mail.example.org").unwrap().replace("/var/lib/apt/lists", &lists.display().to_string());
        let out = std::process::Command::new("sh").args(["-c", &script]).env("PATH", format!("{}:/usr/bin:/bin", dir.path().display())).output().unwrap();
        parse_facts(&String::from_utf8(out.stdout).unwrap())
    };
    program("apt-get", "true");
    program("openssl", "exit 1");
    let system = |facts: &ServerFacts| {
        let r = refresh_with(Some(("v1.2.4", "x")), RefreshState::Fresh, NOW);
        let line = card_for(&r, Some(facts), NOW, false).system.swap_remove(0);
        (line.words.key, line.level)
    };
    program("apt", "echo 'Listing...'; exit 100");
    std::fs::write(lists.join("deb_InRelease"), "").unwrap();
    let failed = ask();
    assert_eq!(failed.updates, Read::NotKnown(Why::Ended { code: 100 }));
    assert_eq!(system(&failed), ("azworkspace-upgrade-updates-unknown".to_string(), Level::Warn));
    assert_eq!(failed.cert_end, Read::NotKnown(Why::Ended { code: 1 }));
    program("apt", "echo 'Listing...'; echo 'a/noble-security 2 amd64 [upgradable from: 1]'; echo 'b/noble 2 amd64 [upgradable from: 1]'");
    assert_eq!(ask().updates, Read::Known(Updates { total: 2, security: 1 }));
    program("apt", "echo 'Listing...'");
    assert_eq!(system(&ask()), ("azworkspace-upgrade-updates-none".to_string(), Level::Ok));
    std::fs::remove_file(lists.join("deb_InRelease")).unwrap();
    assert_eq!(ask().updates, Read::NotKnown(Why::Ended { code: 45 }), "apt never got its lists: that nothing waits means nothing");
}

#[test]
fn the_end_of_a_certificate_is_read_from_the_text_of_openssl() {
    assert_eq!(parse_not_after("Mar  9 10:00:00 2027 GMT"), Some(1_804_586_400));
    assert_eq!(parse_not_after("Dec 9 00:00:00 2026 GMT"), Some(1_796_774_400));
    assert_eq!(parse_not_after("Jan  1 00:00:00 1970 GMT"), Some(0));
    for bad in ["", "garbage", "Foo 9 10:00:00 2027 GMT", "Mar 40 10:00:00 2027 GMT", "Mar 9 25:00:00 2027 GMT", "Mar 9 10:00 2027 GMT", "Mar 9 10:00:00 1800 GMT"] {
        assert_eq!(parse_not_after(bad), None, "{bad:?}");
    }
}

fn refresh_with(newest: Option<(&str, &str)>, state: RefreshState, checked_at: i64) -> Refresh {
    let newest = newest.map(|(tag, body)| Newest {
        tag: tag.to_string(),
        version: parse_version(tag).unwrap(),
        published: Some("2026-12-05".to_string()),
        notes_url: format!("https://github.com/stalwartlabs/stalwart/releases/tag/{tag}"),
        notes_first: notes_say_read_first(body),
    });
    Refresh { cache: ReleaseCache { etag: None, checked_at, newest }, state }
}

fn facts(stalwart: Option<Version>) -> ServerFacts {
    ServerFacts {
        stalwart: stalwart.map_or(Read::NotThere, Read::Known),
        drive: Read::Known(v(0, 2, 0)),
        updates: Read::Known(Updates { total: 0, security: 0 }),
        restart: Read::Known(Restart::NotNeeded),
        cert_end: Read::Known(NOW + 90 * 86_400),
    }
}

/// The card with an approved release of the same version as the newest one of `r`, and without known holes.
fn card_for(r: &Refresh, facts: Option<&ServerFacts>, now: i64, renews: bool) -> UpgradeCard {
    let stalwart = r.cache.newest.as_ref().map_or_else(|| "v1.2.4".to_string(), |n| n.tag.clone());
    let approved = Approved { release: Release { stalwart, cli: "v2.0.1".to_string() }, holes: Vec::new(), ..Approved::default() };
    card(r, &approved, facts, now, renews)
}

#[test]
fn a_version_with_known_holes_is_a_security_update_and_only_the_approved_version_is_offered() {
    let approved = Approved::default();
    let goal = approved.version().unwrap();
    // the project has a newer one that Azlin has not checked
    let r = refresh_with(Some(("v9.0.0", "BREAKING")), RefreshState::Fresh, NOW);
    let c = card(&r, &approved, Some(&facts(Some(v(1, 2, 4)))), NOW, false);
    let line = c.security.as_ref().expect("a security update");
    assert_eq!((line.words.key.as_str(), line.level), ("azworkspace-upgrade-security", Level::Fail));
    assert_eq!(line.words.get("newest"), Some(goal.to_string().as_str()));
    assert_eq!(line.words.get("count"), Some(approved.holes_of(v(1, 2, 4)).len().to_string().as_str()));
    assert_eq!(c.newest.as_ref().map(|n| n.version), Some(goal), "never the one that was not checked");
    assert!(!c.notes_first, "the notes of another release say nothing about this one");
    assert_eq!(c.untested.as_ref().and_then(|w| w.get("tested")), Some(goal.to_string().as_str()));
    // the approved version itself has none, and a newer one of the owner is left alone
    assert!(card(&r, &approved, Some(&facts(Some(goal))), NOW, false).security.is_none());
    let own = card(&r, &approved, Some(&facts(Some(v(9, 0, 0)))), NOW, false);
    assert!(own.security.is_none() && own.state == UpgradeState::Ahead);
    // holes without a serious one are yellow; a hole the approved version still has is not counted
    let hole = |fixed: Version| Hole { advisory: "GHSA-x".to_string(), severity: Severity::Lower, since: None, fixed_in: fixed };
    let some = Approved { holes: vec![hole(goal), hole(v(9, 9, 9))], ..approved };
    let line = security_line(&some, v(1, 2, 4)).unwrap();
    assert_eq!((line.level, line.words.get("count")), (Level::Warn, Some("1")));
}

#[test]
fn a_newer_release_says_so_with_the_date_and_the_notes_link() {
    let r = refresh_with(Some(("v1.3.3", "fixes")), RefreshState::Fresh, NOW);
    let c = card_for(&r, Some(&facts(Some(v(1, 3, 2)))), NOW, true);
    assert_eq!(c.state, UpgradeState::Available);
    assert_eq!(c.headline.key, "azworkspace-upgrade-available");
    assert_eq!((c.headline.get("installed"), c.headline.get("newest")), (Some("1.3.2"), Some("1.3.3")));
    assert_eq!(c.released.as_deref(), Some("2026-12-05"));
    assert_eq!(c.notes_url.as_deref(), Some("https://github.com/stalwartlabs/stalwart/releases/tag/v1.3.3"));
    assert!(!c.notes_first && !c.needs_tick);
    assert!(c.untested.is_none(), "the newest one is the approved one");
    assert_eq!(c.freshness, Freshness::Current);
}

#[test]
fn the_notes_tag_comes_from_the_text_or_from_a_new_major_number_and_asks_for_a_tick() {
    let from_text = refresh_with(Some(("v1.2.5", "## Upgrade instructions\nstep one")), RefreshState::Fresh, NOW);
    let c = card_for(&from_text, Some(&facts(Some(v(1, 2, 4)))), NOW, false);
    assert!(c.notes_first && c.needs_tick);
    let major = refresh_with(Some(("v2.0.0", "fixes")), RefreshState::Fresh, NOW);
    let c = card_for(&major, Some(&facts(Some(v(1, 9, 0)))), NOW, false);
    assert!(c.notes_first && c.needs_tick, "the major number changes");
    // no upgrade to read about when the installed one is the newest
    let same = refresh_with(Some(("v1.2.4", "BREAKING")), RefreshState::Fresh, NOW);
    let c = card_for(&same, Some(&facts(Some(v(1, 2, 4)))), NOW, false);
    assert_eq!(c.state, UpgradeState::Current);
    assert!(!c.notes_first);
    assert!(c.untested.is_none());
    assert_eq!(c.headline.key, "azworkspace-upgrade-current");
}

#[test]
fn an_installed_version_ahead_of_the_newest_and_a_missing_one_are_said_plainly() {
    let r = refresh_with(Some(("v1.2.4", "x")), RefreshState::Fresh, NOW);
    let c = card_for(&r, Some(&facts(Some(v(1, 3, 0)))), NOW, false);
    assert_eq!((c.state, c.headline.key.as_str()), (UpgradeState::Ahead, "azworkspace-upgrade-ahead"));
    let c = card_for(&r, Some(&facts(None)), NOW, false);
    assert_eq!((c.state, c.headline.key.as_str()), (UpgradeState::Unknown, "azworkspace-upgrade-installed-unknown"));
    let c = card_for(&r, None, NOW, false);
    assert_eq!(c.headline.key, "azworkspace-upgrade-installed-unknown");
    assert!(c.programs.is_empty() && c.system.is_empty());
}

#[test]
fn offline_shows_the_last_answer_grey_with_its_age_and_never_as_an_error() {
    let three_days = 3 * 86_400;
    let r = refresh_with(Some(("v1.2.5", "x")), RefreshState::Offline(crate::words::Words::new("azworkspace-upgrade-offline")), NOW - three_days);
    let c = card_for(&r, Some(&facts(Some(v(1, 2, 4)))), NOW, false);
    assert_eq!(c.freshness, Freshness::LastChecked { seconds_ago: three_days });
    assert_eq!(c.state, UpgradeState::Available, "the old answer still counts");
    // never asked, and offline now
    let never = refresh_with(None, RefreshState::Offline(crate::words::Words::new("azworkspace-upgrade-offline")), 0);
    let c = card_for(&never, Some(&facts(Some(v(1, 2, 4)))), NOW, false);
    assert_eq!(c.freshness, Freshness::Never);
    assert_eq!(c.headline.key, "azworkspace-upgrade-current", "the app knows the version it installs without the list");
    assert!(c.system.iter().chain(c.programs.iter()).all(|l| l.level != Level::Fail));
}

#[test]
fn the_program_and_the_system_have_their_own_lines() {
    let r = refresh_with(Some(("v1.2.4", "x")), RefreshState::Fresh, NOW);
    let mut f = facts(Some(v(1, 2, 4)));
    f.updates = Read::Known(Updates { total: 12, security: 3 });
    f.restart = Read::Known(Restart::Needed);
    let c = card_for(&r, Some(&f), NOW, false);
    assert_eq!(c.programs.len(), 1, "one program, azdrive");
    assert_eq!(c.programs[0].words.key, "azworkspace-upgrade-program");
    assert_eq!((c.programs[0].words.get("name"), c.programs[0].words.get("version")), (Some("azdrive"), Some("0.2.0")));
    let mut missing = f.clone();
    missing.drive = Read::NotThere;
    assert_eq!(card_for(&r, Some(&missing), NOW, false).programs[0].words.key, "azworkspace-upgrade-program-missing");
    missing.drive = Read::NotKnown(Why::NoAnswer);
    let unknown = card_for(&r, Some(&missing), NOW, false).programs.swap_remove(0);
    assert_eq!((unknown.words.key.as_str(), unknown.level), ("azworkspace-upgrade-program-unknown", Level::Warn));
    assert_eq!(c.system[0].words.key, "azworkspace-upgrade-updates");
    assert_eq!((c.system[0].words.get("total"), c.system[0].words.get("security")), (Some("12"), Some("3")));
    assert_eq!(c.system[0].level, Level::Warn, "security updates wait");
    assert_eq!(c.system[1].words.key, "azworkspace-upgrade-restart-needed");
    f.updates = Read::Known(Updates { total: 12, security: 0 });
    f.restart = Read::Known(Restart::NotNeeded);
    assert_eq!(card_for(&r, Some(&f), NOW, false).system[0].level, Level::Ok, "ordinary updates are no warning");
    f.updates = Read::Known(Updates { total: 0, security: 0 });
    assert_eq!(card_for(&r, Some(&f), NOW, false).system[0].words.key, "azworkspace-upgrade-updates-none");
    for unknown in [Read::NotThere, Read::NotKnown(Why::NoAnswer)] {
        f.updates = unknown;
        let line = card_for(&r, Some(&f), NOW, false).system.swap_remove(0);
        assert_eq!((line.words.key.as_str(), line.level), ("azworkspace-upgrade-updates-unknown", Level::Warn));
    }
}

#[test]
fn the_certificate_says_its_days_and_that_it_renews_and_warns_before_it_ends() {
    let r = refresh_with(Some(("v1.2.4", "x")), RefreshState::Fresh, NOW);
    let line = |end_in_days: i64, renews: bool| {
        let mut f = facts(Some(v(1, 2, 4)));
        f.cert_end = Read::Known(NOW + end_in_days * 86_400 + 60);
        card_for(&r, Some(&f), NOW, renews).system.into_iter().skip(1).collect::<Vec<_>>()
    };
    let healthy = line(61, true);
    assert_eq!(healthy[0].words.key, "azworkspace-upgrade-cert-days");
    assert_eq!(healthy[0].words.get("days"), Some("61"));
    assert_eq!(healthy[0].level, Level::Ok);
    assert_eq!(healthy[1].words.key, "azworkspace-upgrade-cert-renews");
    assert_eq!(line(61, false).len(), 1, "it says 'renews' only when the server asks for its own certificate");
    assert_eq!(line(13, true)[0].level, Level::Warn);
    assert_eq!(line(14, true)[0].level, Level::Ok);
    let expired = line(-2, true);
    assert_eq!(expired.len(), 1);
    assert_eq!((expired[0].words.key.as_str(), expired[0].level), ("azworkspace-upgrade-cert-expired", Level::Fail));
}
