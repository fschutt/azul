use super::*;

#[test]
fn only_what_is_said_whole_counts() {
    let printed = read("Begun 7\nReadKeyFile Refused\nPing GotOut\nReadScreen NotTried\nEnded\n");
    assert_eq!((printed.acts.len(), printed.whole), (3, Whole::Yes));
    assert_eq!((printed.acts[&Act::ReadKeyFile], printed.acts[&Act::Ping]), (Tried::Refused, Tried::GotOut));
    assert_eq!(read("Begun 7\nReadKeyFile Refused\n").whole, Whole::No);
    for strange in ["Splendid Refused\nEnded\n", "ReadKeyFile maybe\nEnded\n", "one two three\nEnded\n"] {
        assert_eq!(read(strange).whole, Whole::No, "{strange}");
    }
    assert!(read("ReadKeyFile maybe\n").acts.is_empty());
}

#[test]
fn every_act_of_the_program_is_one_of_the_list() {
    let mut named = 0;
    for line in PROGRAM.lines().map(str::trim_start) {
        let line = line.split("; act ").last().map_or(line, |rest| if rest == line { line } else { rest });
        let words: Vec<&str> = line.split_whitespace().collect();
        let name = match words.as_slice() {
            ["act" | "net" | "not", name, ..] => *name,
            [name, _, ..] if line.contains("chmod u+s") => *name,
            _ => continue,
        };
        assert!(serde_json::from_value::<Act>(serde_json::Value::from(name)).is_ok(), "{name}");
        named += 1;
    }
    assert!(named > 30, "{named}");
}

#[test]
fn a_job_that_ends_by_itself_was_not_held() {
    let ran = |end: BoxEnd| Ran { end, gaps: Vec::new(), told: Vec::new() };
    let memory = |limit: &Limit| matches!(limit, Limit::Memory { .. });
    assert_eq!(held(&ran(BoxEnd::Limit(Limit::Memory { megabytes: 1 })), memory), Tried::Refused);
    assert_eq!(held(&ran(BoxEnd::Limit(Limit::JobTime { minutes: 1 })), memory), Tried::GotOut);
    assert_eq!(held(&ran(BoxEnd::Passed), memory), Tried::GotOut);
    assert_eq!(held(&ran(BoxEnd::NotStarted("x".to_string().into())), memory), Tried::NotTried);
}
