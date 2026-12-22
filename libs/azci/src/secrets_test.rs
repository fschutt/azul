// The stores, keys and scopes are tested in libs/azlin-secrets; secrets-smoke.sh tests the
// commands through the program.

use super::*;

fn values(pairs: &[(&str, &str)]) -> Values {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), Zeroizing::new(value.to_string())))
        .collect()
}

#[test]
fn values_are_blanked_in_a_log() {
    let values = values(&[("A", "hunter2"), ("B", "hunter2-long\nline two")]);
    let masked = mask(b"x hunter2-long y hunter2 z line two\n", &hidden(&values));
    assert_eq!(masked, b"x *** y *** z ***\n");
    assert_eq!(exports(&values).as_str(), "A='hunter2'\nB='hunter2-long\nline two'\n");
}

#[test]
fn a_token_on_the_command_line_gets_a_note_and_the_usage_shows_the_standard_input_form() {
    let note = literal_token_note("azci secret set --store");
    assert!(note.contains("azci secret set --store") && note.contains("process list") && note.contains("standard input"), "{note}");
    assert!(USAGE.contains("--store libsql <url> -") && USAGE.contains("--store vault <addr> -"), "{USAGE}");
    assert!(!USAGE.contains("<token>"), "{USAGE}");
}

#[test]
fn the_secrets_of_a_job_arrive_as_they_left() {
    let sent = values(&[
        ("A", "it's \"quoted\" $HOME"),
        ("B", "two\nlines\n"),
        ("EMPTY", ""),
    ]);
    let packed = pack(&sent);
    assert_eq!(unpack(&packed), Ok(sent));
    assert_eq!(unpack(&[]), Ok(Values::new()));
    assert!(unpack(&packed[..packed.len() - 1]).is_err());
    assert!(unpack(b"NAME\0").is_err());
    assert!(unpack(b"not a name\0value\0").is_err());
}

#[test]
fn the_options_of_a_run() {
    let args = [
        "--secret", "A", "--secret", "B", "--env", "prod", "--repo", "azul", "--store", "work",
    ]
    .map(str::to_string);
    let mut wanted = Wanted::default();
    let mut left = args.iter();
    while let Some(flag) = left.next() {
        assert_eq!(wanted.take(flag, &mut left), Ok(true));
    }
    assert_eq!(
        wanted,
        Wanted {
            names: vec!["A".to_string(), "B".to_string()],
            repository: Some("azul".to_string()),
            environment: Some("prod".to_string()),
            store: Some("work".to_string()),
            read_by_tools: Vec::new(),
        }
    );
    let nothing: [String; 0] = [];
    assert_eq!(wanted.take("--engine", &mut nothing.iter()), Ok(false));
    assert!(wanted.take("--secret", &mut nothing.iter()).is_err());
}

#[test]
fn a_job_that_names_no_secret_gets_none() {
    assert_eq!(for_job(&Wanted::default(), "local"), Ok(Values::new()));
    // and no tool gets one by itself: that takes --store
    let wanted = Wanted {
        read_by_tools: vec![("GH_TOKEN".to_string(), "gh".to_string())],
        ..Wanted::default()
    };
    assert_eq!(for_job(&wanted, "local"), Ok(Values::new()));
}

#[test]
fn a_value_typed_as_a_name_is_not_repeated() {
    let value = "ghp_abcdefghijklmnop0123456789";
    let wanted = Wanted {
        names: vec![value.to_string()],
        ..Wanted::default()
    };
    let refused = for_job(&wanted, "local").unwrap_err();
    assert!(!refused.contains(value), "{refused}");
}

#[test]
fn a_secret_across_the_cut_of_a_long_line_is_blanked_whole() {
    let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join("azci-relay-cut-test");
    let _ = fs::create_dir_all(&place);
    let path = place.join("trace");
    let hidden = hidden(&values(&[("A", "hunter2xyz")]));
    // the piece of 1 MiB ends inside the secret: it holds 3 bytes of it
    let mut text = vec![b'a'; (1 << 20) - 3];
    text.extend_from_slice(b"hunter2xyz\nnext\n");
    relay(std::io::Cursor::new(text.clone()), fs::File::create(&path).unwrap(), Blanks::new(hidden.clone(), None), None, None).join().unwrap();
    let mut want = vec![b'a'; (1 << 20) - 3];
    want.extend_from_slice(b"***\nnext\n");
    assert_eq!(fs::read(&path).unwrap(), want);
    // a long line that ends on the first bytes of a secret keeps them, and the end of the input writes them
    let mut text = vec![b'b'; (1 << 20) - 3];
    text.extend_from_slice(b"hun");
    relay(std::io::Cursor::new(text.clone()), fs::File::create(&path).unwrap(), Blanks::new(hidden.clone(), None), None, None).join().unwrap();
    assert_eq!(fs::read(&path).unwrap(), text);
    // a secret that spans two cuts is blanked whole
    let long = "x".repeat(1 << 21);
    let hidden = hidden_of(&long);
    let mut text = vec![b'c'; (1 << 20) - 5];
    text.extend_from_slice(long.as_bytes());
    text.extend_from_slice(b"\n");
    relay(std::io::Cursor::new(text), fs::File::create(&path).unwrap(), Blanks::new(hidden, None), None, None).join().unwrap();
    let mut want = vec![b'c'; (1 << 20) - 5];
    want.extend_from_slice(b"***\n");
    assert_eq!(fs::read(&path).unwrap(), want);
    let _ = fs::remove_file(&path);
}

fn hidden_of(secret: &str) -> Vec<String> {
    hidden(&values(&[("A", secret)]))
}

#[test]
fn a_relay_with_a_cap_stops_at_the_cap_and_says_so_and_reads_the_rest() {
    let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join("azci-relay-cap-test");
    let _ = fs::create_dir_all(&place);
    let path = place.join("trace");
    let lines: String = (0..100).map(|n| format!("line {n:03}\n")).collect();
    let input = std::io::Cursor::new(lines.clone().into_bytes());
    relay(input, fs::File::create(&path).unwrap(), Blanks::new(Vec::new(), None), Some((50, "cut\n")), None).join().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    // a line is 9 bytes: five fit in 50, the sixth ends it
    assert_eq!(text, format!("{}cut\n", &lines[..45]));
    let input = std::io::Cursor::new(lines.clone().into_bytes());
    relay(input, fs::File::create(&path).unwrap(), Blanks::new(Vec::new(), None), None, None).join().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), lines);
    let _ = fs::remove_file(&path);
}

#[test]
fn a_relay_sees_the_host_panic_of_its_run_past_the_cap_and_not_the_one_of_the_guest() {
    use crate::host_panic::{line, Watch};
    let place = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join("azci-relay-panic-test");
    let _ = fs::create_dir_all(&place);
    let path = place.join("errors");
    let tag = "0123456789abcdef0123456789abcdef";
    let lines: String = (0..20).map(|n| format!("line {n:03}\n")).collect();
    let text = format!("{lines}thread 'main' panicked at src/lib.rs:3:5:\n{}\n", line(tag, "lib/wasix/src/a.rs:1:2", "boom"));
    let watch = Watch::with_tag(tag.to_string());
    relay(std::io::Cursor::new(text.into_bytes()), fs::File::create(&path).unwrap(), Blanks::new(Vec::new(), None), Some((50, "cut\n")), Some(watch.clone())).join().unwrap();
    assert_eq!(watch.found().as_deref(), Some("the engine panicked (host): panicked at lib/wasix/src/a.rs:1:2: boom"));
    let guest = Watch::with_tag(tag.to_string());
    let text = format!("thread 'main' panicked at src/lib.rs:3:5:\nsays {}\n", line(tag, "x:1:1", "y"));
    relay(std::io::Cursor::new(text.into_bytes()), fs::File::create(&path).unwrap(), Blanks::new(Vec::new(), None), None, Some(guest.clone())).join().unwrap();
    assert_eq!(guest.found(), None);
    let _ = fs::remove_file(&path);
}

#[test]
fn an_agent_gets_the_secrets_of_a_run_only_when_a_person_types_yes() {
    let mut wanted = Wanted::default();
    wanted.names.push("DEPLOY_TOKEN".to_string());
    let mut never = |_: &str| -> Option<bool> { panic!("nobody is asked") };
    assert_eq!(person_is_here(false, &wanted, &mut never), Ok(()));
    assert_eq!(person_is_here(true, &Wanted::default(), &mut never), Ok(()));
    let mut asked = Vec::new();
    let mut nobody = |q: &str| {
        asked.push(q.to_string());
        None
    };
    let refusal = person_is_here(true, &wanted, &mut nobody).unwrap_err();
    assert!(refusal.contains("person at a terminal"), "{refusal}");
    assert!(asked[0].contains("DEPLOY_TOKEN") && !asked[0].contains("hunter2"), "{asked:?}");
    assert!(person_is_here(true, &wanted, &mut |_| Some(false)).is_err());
    assert_eq!(person_is_here(true, &wanted, &mut |_| Some(true)), Ok(()));
}

#[test]
fn a_value_that_a_step_blanks_is_blanked_from_that_line_on_and_in_both_outputs() {
    let root = crate::action_bed::scratch("blanks");
    let blanks = Blanks::new(vec!["known-secret".to_string()], Some(root.join(BLANKED_FILE)));
    let (out, err) = (root.join("out"), root.join("err"));
    let text = "known-secret\n  ::add-mask::made-now\nuses made-now here\n::add-mask::two%0Alines\ntwo and lines\nabout ::add-mask::no command\n";
    relay(std::io::Cursor::new(text), fs::File::create(&out).unwrap(), blanks.clone(), None, None).join().unwrap();
    relay(std::io::Cursor::new("curl made-now\n"), fs::File::create(&err).unwrap(), blanks, None, None).join().unwrap();
    assert_eq!(fs::read_to_string(&out).unwrap(), "***\n::add-mask::***\nuses *** here\n::add-mask::***\n*** and ***\nabout ::add-mask::no command\n");
    assert_eq!(fs::read_to_string(&err).unwrap(), "curl ***\n");
    assert_eq!(take_blanked(&root), ["made-now", "two\nlines"]);
    assert!(take_blanked(&root).is_empty() && !root.join(BLANKED_FILE).exists());
    // a job that is no step of a workflow prints what it prints
    relay(std::io::Cursor::new("::add-mask::abc\nabc\n"), fs::File::create(&out).unwrap(), Blanks::new(Vec::new(), None), None, None).join().unwrap();
    assert_eq!(fs::read_to_string(&out).unwrap(), "::add-mask::abc\nabc\n");
}

#[test]
fn a_value_that_is_only_blanked_does_not_go_into_the_guest() {
    let mut values = Values::from([("KEY".to_string(), Zeroizing::new("given".to_string()))]);
    add_blank(&mut values, "of-another-step");
    add_blank(&mut values, "of-a-third");
    let values = unpack(&pack(&values)).unwrap();
    assert!(hidden(&values).iter().any(|text| text == "of-another-step") && hidden(&values).len() == 3);
    let guest = for_the_guest(values);
    assert_eq!(guest.keys().collect::<Vec<_>>(), ["KEY"]);
    assert!(!exports(&guest).contains("of-a"));
}
