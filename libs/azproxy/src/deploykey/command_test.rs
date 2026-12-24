use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::{
    cli,
    deploykey::{
        bed::{Bed, CLOSED, NOW, WIDER},
        take,
        ticket::Do,
    },
    fixtures::HOST,
    records::secret_text,
};

/// Runs a command line on the owner's computer, for the proxy of the bed.
fn go(bed: &Bed, line: &[&str]) -> (i32, String, String) {
    let home = bed.dir.path().join("owner");
    if !home.is_dir() {
        std::fs::create_dir_all(&home).unwrap();
        std::fs::set_permissions(&home, PermissionsExt::from_mode(0o700)).unwrap();
        perm::write_file(&Home::new(&home).control_key_file(), secret_text(&bed.owner).as_bytes(), 0o600, true).unwrap();
    }
    let root = bed.proxy.root().display().to_string();
    let words: Vec<String> = ["deploy-key"].iter().chain(line).chain(&["--site", HOST, "--root", &root]).map(|word| (*word).to_string()).collect();
    let env = Env { home: Some(home), now: NOW, ..Env::default() };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::run(&words, &env, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn a_key_is_made_shown_once_listed_and_stopped() {
    let bed = Bed::new();
    let (code, out, err) = go(&bed, &["create", "GitHub", "--may", "live", "--days", "30"]);
    assert_eq!(code, 0, "{err}");
    let key = out.lines().find(|line| line.starts_with("azlin-deploy-1:")).unwrap_or_else(|| panic!("{out}"));
    assert_eq!(out.matches("azlin-deploy-1:").count(), 1);
    let secret = Secret::from_text(key).unwrap();
    assert_eq!(bed.upload(&secret, Do::Live, 2, CLOSED), Ok(take::Done::Live));
    let (code, out, _) = go(&bed, &["list"]);
    assert!(code == 0 && out.contains("GitHub  may live  until ") && !out.contains("azlin-deploy-1:"), "{out}");
    let (_, out, _) = go(&bed, &["list", "--json"]);
    let shown: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((shown["keys"][0]["name"].as_str(), shown["keys"][0]["until"].as_u64()), (Some("GitHub"), Some(NOW + 30 * 86_400)), "{shown}");
    // Nothing of the secret half is on the server or on the computer of the owner.
    let seed = key.rsplit(':').next().unwrap();
    for file in [list::file(&bed.site), crate::deploykey::list::dir(&bed.site).join("let.txt")] {
        assert!(!std::fs::read_to_string(file).unwrap().contains(seed));
    }
    let (code, out, _) = go(&bed, &["revoke", "GitHub"]);
    assert!(code == 0 && out.contains("is stopped") && out.contains("stays live"), "{out}");
    assert!(bed.upload(&secret, Do::Live, 3, CLOSED).is_err());
    assert!(go(&bed, &["list"]).1.contains("has no deploy keys"));
}

#[test]
fn a_key_goes_into_a_new_file_that_only_the_person_reads() {
    let bed = Bed::new();
    let file = bed.dir.path().join("key.txt");
    let path = file.to_str().unwrap();
    let (code, out, err) = go(&bed, &["create", "GitHub", "--may", "preview", "--key-file", path]);
    assert!(code == 0 && !out.contains("azlin-deploy-1:"), "{out}{err}");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(Secret::from_text(&std::fs::read_to_string(&file).unwrap()).is_ok());
    let (code, _, err) = go(&bed, &["create", "Forgejo", "--may", "preview", "--key-file", path]);
    assert!(code == exit::USAGE && err.contains("is there already"), "{err}");
    // A key that no server took is in no file.
    let other = bed.dir.path().join("other.txt");
    let (code, _, _) = go(&bed, &["create", "GitHub", "--may", "preview", "--key-file", other.to_str().unwrap()]);
    assert!(code == exit::REFUSED && !other.exists());
}

#[test]
fn a_version_that_wants_more_is_named_before_it_is_let_live() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Ask);
    bed.upload(&secret, Do::Ask, 2, CLOSED).unwrap();
    assert!(go(&bed, &["list"]).1.contains("version 2 waits for you") && go(&bed, &["list"]).1.contains("asks for nothing new"));
    let (code, out, err) = go(&bed, &["approve", "2"]);
    assert_eq!((code, bed.live()), (0, 2), "{out}{err}");
    bed.upload(&secret, Do::Ask, 3, WIDER).unwrap();
    let (code, out, err) = go(&bed, &["approve", "3"]);
    assert!(code == exit::REFUSED && out.contains("api.example.net") && err.contains("--yes"), "{out}{err}");
    assert_eq!(bed.live(), 2);
    // A yes to what was shown on a screen is no yes to something else.
    let (code, _, err) = go(&bed, &["approve", "3", "--yes", "--asks", &"00".repeat(32)]);
    assert!(code == exit::REFUSED && err.contains("not what was shown") && bed.live() == 2, "{err}");
    let shown: Value = serde_json::from_str(&go(&bed, &["list", "--json"]).1).unwrap();
    let asks = shown["waiting"][0]["asks"].as_str().unwrap().to_string();
    assert_eq!((go(&bed, &["approve", "3", "--yes", "--asks", &asks]).0, bed.live()), (0, 3));
    let (code, _, err) = go(&bed, &["approve", "3"]);
    assert!(code == exit::REFUSED && err.contains("no version 3"), "{err}");
}

#[test]
fn a_key_is_rotated_and_the_ones_of_an_account_are_listed() {
    let bed = Bed::new();
    assert_eq!(go(&bed, &["create", "GitHub", "--may", "live", "--by", "ac-1f2e"]).0, 0);
    assert_eq!(go(&bed, &["create", "Forgejo", "--may", "ask"]).0, 0);
    let (_, out, _) = go(&bed, &["list", "--by", "ac-1f2e"]);
    assert!(out.contains("GitHub") && out.contains("made by ac-1f2e") && !out.contains("Forgejo"), "{out}");
    let (code, out, err) = go(&bed, &["rotate", "GitHub", "--json"]);
    assert_eq!(code, 0, "{err}");
    let said: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((said["name"].as_str(), said["may"].as_str()), (Some("GitHub"), Some("live")));
    let new = Secret::from_text(said["key"].as_str().unwrap()).unwrap();
    assert_eq!(bed.upload(&new, Do::Live, 2, CLOSED), Ok(take::Done::Live));
    assert!(go(&bed, &["list", "--by", "ac-1f2e"]).1.contains("no deploy keys") && go(&bed, &["list"]).1.contains("made by the owner"));
    assert!(go(&bed, &["rotate", "Nobody"]).0 != 0 && go(&bed, &["create", "x", "--may", "live", "--by", "a@b.c"]).0 != 0);
}

#[test]
fn words_that_do_not_go_together_are_refused() {
    let bed = Bed::new();
    for (line, word) in [
        (vec!["create"], "a name for the key"),
        (vec!["create", "GitHub"], "--may"),
        (vec!["create", "GitHub", "--may", "everything"], "none of preview"),
        (vec!["create", "GitHub", "--may", "live", "--days", "0"], "1 to 366"),
        (vec!["create", "GitHub", "--may", "live", "--mb-day", "x"], "is a number"),
        (vec!["revoke"], "the name or the id"),
        (vec!["approve"], "the number of the version"),
        (vec!["list", "GitHub"], "takes no name"),
        (vec!["delete", "GitHub"], "there is no"),
    ] {
        let (code, out, err) = go(&bed, &line);
        assert!(code == exit::USAGE && err.contains(word), "{line:?}: {out}{err}");
    }
    assert!(list::held(&bed.site, NOW).unwrap().is_none());
}

#[test]
fn what_the_servers_say_of_a_version_counts_when_they_agree() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Ask);
    bed.upload(&secret, Do::Ask, 4, WIDER).unwrap();
    let keys = list::held(&bed.site, NOW).unwrap();
    let state = owner::state(&bed.site, NOW);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut state = state.clone();
        change(&mut state);
        Ok(state)
    };
    let of = |states: Vec<Result<Value, String>>| Seen { held: keys.clone(), servers: states.into_iter().enumerate().map(|(at, state)| (format!("server {at}"), state)).collect(), ..Seen::default() };
    let one = waiting(&of(vec![Ok(state.clone()), Err("off".to_string())]));
    assert_eq!((one.len(), one[0].key.as_str(), one[0].on.len()), (1, "GitHub", 1));
    let (_, new) = one[0].asks.clone().unwrap();
    assert!(new.len() == 1 && new[0].contains("api.example.net"), "{new:?}");
    // With a server that is silent the owner reads all of it: what was "let before" is the word of the one that answered.
    assert!(one[0].all.len() > 1 && one[0].all.contains(&new[0]), "{:?}", one[0].all);
    // One of two says that it asks for nothing new, or that the owner let more before.
    let let_ = state["let"].clone();
    for lie in [with(&|state| state["waiting"][0]["asks"] = let_.clone()), with(&|state| state["let"] = state["waiting"][0]["asks"].clone())] {
        assert!(waiting(&of(vec![Ok(state.clone()), lie]))[0].asks.is_err());
    }
    // A ticket that no key of the list signed is none.
    let forged = with(&|state| state["waiting"][0]["ticket"] = json!(state["waiting"][0]["ticket"].as_str().unwrap().replace("\"version\":4", "\"version\":5")));
    assert!(waiting(&of(vec![forged])).is_empty());
    let text = lines(HOST, &of(vec![Ok(state.clone()), with(&|state| state["serial"] = json!(1)), Err("off\u{202e}".to_string())]), NOW);
    assert!(text.contains("server 1: has an older list") && text.contains("server 2: did not answer"), "{text}");
}

#[test]
fn a_server_that_cannot_be_asked_is_as_silent_as_one_that_is_off() {
    let seen = Seen { servers: vec![("a".to_string(), Ok(json!({}))), ("b".to_string(), Err("off".to_string()))], unknown: vec!["0a1b2c3d4e5f60718293".to_string()], ..Seen::default() };
    assert_eq!(silent(&seen), ["b did not answer", "this computer does not know the server 0a1b2c3d4e5f"]);
    assert!(silent(&Seen { servers: vec![("a".to_string(), Ok(Value::Null))], ..Seen::default() }).is_empty());
}

#[test]
fn many_small_wishes_hide_no_large_one() {
    let many: Vec<azlin_sdt::asks::Ask> = (0..200).map(|at| azlin_sdt::asks::Ask::new(Group::Outgoing, &["load", &format!("h{at}.example")], None)).chain([azlin_sdt::asks::Ask::new(Group::Exposed, &["secret-file", "/.env"], None), azlin_sdt::asks::Ask::new(Group::Secret, &["DB_URL"], None)]).collect();
    let new = new_lines(&Asks::from_list(many).unwrap(), &Asks::from_list(Vec::new()).unwrap());
    assert!(new.iter().any(|line| line.contains("DB_URL")) && new.iter().any(|line| line.contains(".env")) && new.iter().any(|line| line.contains("and 160 more")), "{new:?}");
}

/// The commands for the servers of a network.
#[cfg(feature = "install")]
mod on_servers {
    use super::*;
    use crate::visitor::wiring::owner_side::{rows, Computer};

    #[test]
    fn a_key_is_called_stopped_only_where_a_server_said_so() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        let at = format!("--site {HOST} --network main");
        let (code, text, heard) = bed.go(&format!("deploy-key create GitHub --may live {at}"));
        assert_eq!((code, heard), (0, rows(&[("a", "done"), ("b", "done")])), "{text}");
        bed.ssh.off.lock().unwrap().push("b".to_string());
        bed.later();
        let (code, text, heard) = bed.go(&format!("deploy-key revoke GitHub {at}"));
        assert_eq!((code, heard), (75, rows(&[("a", "done"), ("b", "not-reached")])), "{text}");
        assert!(text.contains("is stopped on a, and NOT on b") && text.contains("can still put versions there"), "{text}");
        assert!(!text.contains("previews are closed"), "{text}");
        // Said again when b is there: now it is so everywhere.
        bed.ssh.off.lock().unwrap().clear();
        bed.later();
        let (code, text, heard) = bed.go(&format!("deploy-key revoke GitHub {at}"));
        assert_eq!((code, heard), (0, rows(&[("a", "done"), ("b", "done")])), "{text}");
        assert!(text.contains("is stopped on a, b") && text.contains("previews are closed"), "{text}");
    }

    #[test]
    fn the_json_of_a_stop_has_a_row_for_each_server() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        let at = format!("--site {HOST} --network main");
        assert_eq!(bed.go(&format!("deploy-key create GitHub --may live {at}")).0, 0);
        bed.ssh.off.lock().unwrap().push("b".to_string());
        bed.later();
        let (code, text, _) = bed.go(&format!("deploy-key revoke GitHub {at} --json"));
        let at = text.find("{\n").unwrap_or_else(|| panic!("{text}"));
        let shown: Value = serde_json::Deserializer::from_str(&text[at..]).into_iter().next().unwrap().unwrap();
        assert_eq!((code, shown["end"].as_str(), shown["exit"].as_i64(), shown["key"].as_str()), (75, Some("not-known"), Some(75), Some("GitHub")), "{shown}");
        let states: Vec<Option<&str>> = shown["servers"].as_array().unwrap().iter().map(|row| row["state"].as_str()).collect();
        assert_eq!(states, [Some("done"), Some("not-reached")], "{shown}");
    }

    #[test]
    fn a_list_of_the_keys_with_a_silent_server_is_not_the_whole_one() {
        let bed = Computer::new(&["a", "b"], &["a", "b"]);
        let list = format!("deploy-key list --site {HOST} --network main");
        assert_eq!(bed.go(&list).0, 0);
        bed.ssh.off.lock().unwrap().push("b".to_string());
        assert_eq!(bed.go(&list).0, 75);
        // b is back with the list of before: its key works there still.
        assert_eq!(bed.go(&format!("deploy-key create GitHub --may live --site {HOST} --network main")).0, 75);
        bed.ssh.off.lock().unwrap().clear();
        assert_eq!(bed.go(&list).0, 75, "b has another list than a");
        bed.later();
        assert_eq!(bed.go(&format!("deploy-key create Forgejo --may live --site {HOST} --network main")).0, 0);
        assert_eq!(bed.go(&list).0, 0);
    }
}
