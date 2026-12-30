//! `azctl map time-servers`: what stands in the file of the operator is what the signed map says, and the plan shows him each server that
//! comes and each that goes.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use azlin_proto::placement::time_servers::TimeKey;
use clap::Parser;

use super::super::changes::changes;
use super::*;

#[derive(clap::Parser)]
struct Line {
    #[command(flatten)]
    args: TimeServersArgs,
}

/// What `azctl map time-servers` followed by `words` makes of a new cluster. `FILE` is a file with `text` in it.
fn after(words: &str, text: &str) -> Result<TimeServers, String> {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("time.json");
    std::fs::write(&file, text).expect("writes");
    let file = file.display().to_string();
    let words = words
        .split_whitespace()
        .map(|word| if word == "FILE" { file.as_str() } else { word });
    let line = std::iter::once("time-servers").chain(words);
    let line = Line::try_parse_from(line).map_err(|e| e.to_string())?;
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 0);
    let servers = line.args.read().map_err(|e| e.to_string())?;
    set_time_servers(&mut map, servers).map_err(|e| e.to_string())?;
    Ok(map.time_servers)
}

/// A list as the operator writes it, with the servers of the fixtures.
const LIST: &str = r#"[
  {"operator": "one", "host": "time.one.example", "key": "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo="},
  {"operator": "two", "host": "time.two.example", "key": "PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw="},
  {"operator": "three", "host": "2001:db8::7", "key": "/FHNjmIYoaONpH7QAjDwWAgW7RO6MwOsXeuRFUiQgCU="}
]"#;

#[test]
fn the_operator_names_the_time_servers_in_a_file() {
    let these = TimeServers::These(fixture::time_servers());
    assert_eq!(after("these --file FILE", LIST), Ok(these));
    assert_eq!(after("program", ""), Ok(TimeServers::OfTheProgram));
}

/// RED when a slip reaches the draft: no file, a file that is none, a list of two operators, a port that no server asks at.
#[test]
fn a_slip_changes_nothing() {
    for words in [
        "",
        "these",
        "program --file FILE",
        "these --file FILE/none",
        "others",
    ] {
        assert!(after(words, LIST).is_err(), "{words:?}");
    }
    for (from, to) in [
        ("\"three\"", "\"two\""),
        ("time.one.example", "time.one.example:5319"),
        ("\"host\": \"time.two.example\", ", ""),
        (
            "\"operator\": \"two\"",
            "\"operator\": \"two\", \"port\": 1",
        ),
        ("]", ""),
    ] {
        let text = LIST.replace(from, to);
        assert_ne!(text, LIST, "setup: {from}");
        assert!(after("these --file FILE", &text).is_err(), "{from} to {to}");
    }
}

/// The lines of the plan from the one list to the other.
fn lines(old: TimeServers, new: TimeServers) -> Vec<String> {
    let of = |time_servers| ClusterMap {
        time_servers,
        ..fixture::first("eu1", Rule::ONE_SERVER, 0)
    };
    changes(Some(&of(old)), &of(new))
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// RED when the plan hides whom the servers will ask: the operator signs what he reads there.
#[test]
fn the_plan_shows_each_time_server_that_comes_and_goes() {
    let these = |change: fn(&mut Vec<TimeServer>)| {
        let mut servers = fixture::time_servers();
        change(&mut servers);
        TimeServers::These(servers)
    };
    let whole = lines(TimeServers::OfTheProgram, these(|_| ()));
    assert_eq!(whole.len(), 1, "{whole:?}");
    assert!(whole[0].contains("from program to "), "{whole:?}");
    for server in fixture::time_servers() {
        let shown = [server.host, server.operator, server.key.to_string()];
        assert!(shown.iter().all(|s| whole[0].contains(s)), "{whole:?}");
    }
    // another key for one server: that server alone, with both keys
    let other = lines(
        these(|_| ()),
        these(|servers| servers[1].key = TimeKey::from_bytes([9; 32])),
    );
    let [_, was, _] = fixture::TIME_KEYS;
    let is = format!("{}CQk=", "CQkJ".repeat(10));
    let host = "time.two.example of two";
    let want = format!(
        "the cluster: its list of time servers changes from {host} (key {was}) to {host} (key {is})"
    );
    assert_eq!(other, [want]);
    let turned = lines(these(|_| ()), these(|servers| servers.reverse()));
    assert_eq!(turned.len(), 1, "{turned:?}");
}
