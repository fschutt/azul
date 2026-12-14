use super::*;

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn without_an_event_and_without_an_input_there_is_no_run() {
    assert_eq!(Event::from_args(None, &[]).unwrap(), None);
}

#[test]
fn an_input_alone_is_the_input_of_a_dispatch() {
    let event = Event::from_args(None, &args(&["Run_Mode=deploy"])).unwrap().unwrap();
    assert_eq!(event.name, "workflow_dispatch");
    assert_eq!(event.inputs.get("run_mode").map(String::as_str), Some("deploy"));
}

#[test]
fn an_event_has_a_name_like_those_of_github() {
    let long = "a".repeat(65);
    for bad in ["", "Push", "pull request", "push;rm", long.as_str()] {
        assert!(Event::from_args(Some(bad), &[]).is_err(), "{bad:?}");
    }
    for good in ["push", "pull_request", "workflow_dispatch", "schedule", "release"] {
        assert_eq!(Event::from_args(Some(good), &[]).unwrap().unwrap().name, good);
    }
}

#[test]
fn an_input_that_is_wrong_is_refused_with_its_name() {
    let refused = |inputs: &[&str]| Event::from_args(Some("workflow_dispatch"), &args(inputs)).unwrap_err();
    assert!(refused(&["run_mode"]).contains("name=value"));
    assert!(refused(&["=x"]).contains("letters, digits"));
    assert!(refused(&["a b=x"]).contains("letters, digits"));
    assert!(refused(&["a=1", "A=2"]).contains("given twice"));
    let long = format!("a={}", "x".repeat(65_536));
    assert!(refused(&[long.as_str()]).contains("65535"));
    let many: Vec<String> = (0..101).map(|i| format!("a{i}=x")).collect();
    assert!(Event::from_args(Some("workflow_dispatch"), &many).unwrap_err().contains("at most 100"));
    // a value may be empty, and may hold an equals sign
    let event = Event::from_args(Some("workflow_dispatch"), &args(&["a=", "b=c=d"])).unwrap().unwrap();
    assert_eq!(event.inputs.get("a").map(String::as_str), Some(""));
    assert_eq!(event.inputs.get("b").map(String::as_str), Some("c=d"));
}

#[test]
fn only_a_dispatch_has_inputs() {
    let why = Event::from_args(Some("push"), &args(&["a=1"])).unwrap_err();
    assert!(why.contains("workflow_dispatch") && why.contains("push"), "{why}");
}

#[test]
fn a_dispatch_tells_the_reader_its_inputs_as_texts() {
    let event = Event::from_args(Some("workflow_dispatch"), &args(&["run_mode=deploy"])).unwrap().unwrap();
    let facts = event.facts();
    assert_eq!(facts.get("github.event_name"), Value::Text("workflow_dispatch".to_string()));
    assert_eq!(facts.get("github.event.inputs.run_mode"), Value::Text("deploy".to_string()));
    // an input it was not given is not known here: the reader fills in the default of the file
    assert!(facts.get("github.event.inputs.other").is_unknown());
}

#[test]
fn another_event_has_no_inputs() {
    let facts = Event::from_args(Some("push"), &[]).unwrap().unwrap().facts();
    assert_eq!(facts.get("github.event_name"), Value::Text("push".to_string()));
    assert_eq!(facts.get("github.event.inputs.run_mode"), Value::Null);
    assert_eq!(facts.get("inputs.run_mode"), Value::Null);
    // the inputs of a called workflow come from the job that calls it
    let called = Event::from_args(Some("workflow_call"), &[]).unwrap().unwrap().facts();
    assert_eq!(called.get("github.event.inputs.run_mode"), Value::Null);
    assert!(called.get("inputs.run_mode").is_unknown());
}

#[test]
fn the_run_is_told_in_a_few_words() {
    assert_eq!(describe(&Context::new()), None);
    let push = Event::from_args(Some("push"), &[]).unwrap().unwrap().facts();
    assert_eq!(describe(&push).as_deref(), Some("push"));
    let dispatch = Event::from_args(Some("workflow_dispatch"), &args(&["run_mode=deploy", "demos_only="])).unwrap().unwrap().facts();
    assert_eq!(describe(&dispatch).as_deref(), Some("workflow_dispatch with demos_only=, run_mode=deploy"));
    let bare = Event::from_args(Some("workflow_dispatch"), &[]).unwrap().unwrap().facts();
    assert_eq!(describe(&bare).as_deref(), Some("workflow_dispatch"));
    let long = format!("a={}", "x".repeat(100));
    let cut = describe(&Event::from_args(None, &args(&[long.as_str()])).unwrap().unwrap().facts()).unwrap();
    assert!(cut.ends_with("..."), "{cut}");
    assert!(cut.chars().count() < 80, "{cut}");
}
