//! The Runners screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with.

use azworkspace_core::runners_sample::sample_with_runners;

use super::*;
use crate::screen::Stage;

/// The sample with runners (three runners, four secret names) and its owner who acts.
fn world() -> (Workspace, Stage) {
    (sample_with_runners(), Stage::new("anna@example.org"))
}

/// What the commands are, in the order they came.
fn shape(cmds: &[Cmd]) -> Vec<&'static str> {
    cmds.iter()
        .map(|cmd| match cmd {
            Cmd::Open(_) => "open",
            Cmd::Close => "close",
            Cmd::Notice(None) => "quiet",
            Cmd::Notice(Some(_)) => "notice",
            Cmd::Save => "save",
            Cmd::Copy(_) | Cmd::CopySays(..) | Cmd::CopySecret(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::AddServer(_)) => "add-server",
            Cmd::Out(Out::Mesh(_)) => "mesh",
        })
        .collect()
}

/// The words the commands say.
fn said(cmds: &[Cmd]) -> Option<&Words> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words),
        _ => None,
    })
}

fn said_key(cmds: &[Cmd]) -> Option<&str> {
    said(cmds).map(|words| words.key.as_str())
}

/// A press of a button with the facts of the stage.
fn go(st: &mut RunnersUi, model: &mut Workspace, stage: &Stage, sheet: Option<&RunnerSheet>, act: RunnersAct) -> Vec<Cmd> {
    update(st, model, &stage.facts(), sheet, act)
}

fn no_tests() -> Rules {
    Rules { tests: false, ..Rules::default() }
}

fn draft_of(id: &str, was: Rules, rules: Rules) -> Box<Draft> {
    Box::new(Draft { id: id.to_string(), was, rules })
}

/// The switch "Tests" of the runner `id`, with the defaults before.
fn no_tests_of(id: &str) -> RunnersAct {
    RunnersAct::Draft(draft_of(id, Rules::default(), no_tests()))
}

#[test]
fn a_change_is_held_until_it_is_saved_and_shown_only_for_its_runner() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    let saved = Rules::default();
    assert_eq!(shape(&go(&mut st, &mut model, &stage, None, RunnersAct::SaveRules)), Vec::<&str>::new(), "nothing to save");
    go(&mut st, &mut model, &stage, None, no_tests_of("a"));
    assert_eq!(shown_rules(&st, "a", &saved), &no_tests());
    assert_eq!(shown_rules(&st, "b", &saved), &saved);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::SaveRules);
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::Mesh(MeshAct::SaveRules(draft)))] if draft.id == "a" && draft.was == saved && draft.rules == no_tests()));
    assert_eq!(shown_rules(&st, "a", &saved), &no_tests(), "a refusal loses nothing");
}

#[test]
fn a_change_goes_when_it_is_held_and_when_somebody_else_was_first() {
    use azworkspace_core::runner_rules::{Follows, Hardware, Heavy, Native, Runner};
    let (mut model, stage) = world();
    let list = |rules: Rules| {
        let runner = |id: &str, rules: Rules| Runner { id: id.to_string(), name: "build".to_string(), this: false, keeper: false, agent: false, rules, follows: Follows::Silent, heavy: Heavy::NotSaid, compute: Hardware::NotSaid, native: Native::NotSaid };
        RunnerList { version: 1, may_sign: true, list: vec![runner("a", rules)] }
    };
    let mut st = RunnersUi::default();
    go(&mut st, &mut model, &stage, None, no_tests_of("a"));
    assert_eq!(settle(&mut st, &list(Rules::default()), None), None);
    assert!(st.draft.is_some(), "a look takes no change away");
    // the second switch keeps what the first one was made from
    let both = Rules { builds: false, ..no_tests() };
    go(&mut st, &mut model, &stage, None, RunnersAct::Draft(draft_of("a", both.clone(), both.clone())));
    assert!(st.draft.as_ref().is_some_and(|draft| draft.was == Rules::default() && draft.rules == both));
    // the first one was saved while the second one was pressed
    let (first, of_another) = (draft_of("a", Rules::default(), no_tests()), draft_of("b", Rules::default(), no_tests()));
    let (mut late, mut second) = (st.clone(), st.clone());
    assert_eq!(settle(&mut st, &list(no_tests()), Some(&first)), None);
    assert!(st.draft.as_ref().is_some_and(|draft| draft.was == no_tests() && draft.rules == both));
    // what was saved for another runner, or changed again since, says nothing for this one
    assert_eq!(settle(&mut late, &list(no_tests()), Some(&of_another)).as_deref(), Some("build"));
    assert_eq!(settle(&mut second, &list(Rules { compute: true, ..no_tests() }), Some(&first)).as_deref(), Some("build"));
    // somebody else saved something
    assert_eq!(settle(&mut st, &list(Rules { heavy: Some(false), ..no_tests() }), None).as_deref(), Some("build"));
    assert!(st.draft.is_none());
    // a sender that left the network is not signed: the change is held without it
    let gone = Rules { senders: Some(["a".to_string(), "left".to_string()].into()), ..Rules::default() };
    go(&mut st, &mut model, &stage, None, RunnersAct::Draft(draft_of("a", Rules::default(), gone)));
    assert_eq!(settle(&mut st, &list(Rules { senders: Some(["a".to_string()].into()), ..Rules::default() }), None), None);
    assert!(st.draft.is_none());
}

#[test]
fn another_runner_opens_closed_and_without_the_change_of_the_last_one() {
    let (mut model, mut stage) = world();
    let mut st = RunnersUi::default();
    assert_eq!(shape(&go(&mut st, &mut model, &stage, None, RunnersAct::OpenRunner("a".to_string()))), ["quiet"]);
    go(&mut st, &mut model, &stage, None, RunnersAct::Advanced);
    go(&mut st, &mut model, &stage, None, no_tests_of("a"));
    go(&mut st, &mut model, &stage, None, RunnersAct::OpenRunner("a".to_string()));
    assert!(st.advanced && st.draft.is_some(), "the same one stays as it is");
    stage.phone = true;
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::OpenRunner("b".to_string()));
    assert_eq!(shape(&cmds), ["quiet", "open"], "a phone shows it as a sheet");
    assert!(!st.advanced && st.draft.is_none());
}

#[test]
fn a_member_gets_words_and_nothing_changes() {
    let (mut model, mut stage) = world();
    stage.actor = "clara@example.org".to_string();
    let before = model.runners.clone();
    let mut st = RunnersUi::default();
    for act in [no_tests_of("a"), RunnersAct::AddRunner, RunnersAct::RemoveSecret("sec-1".to_string())] {
        assert_eq!(said_key(&go(&mut st, &mut model, &stage, None, act)), Some("azworkspace-runners-not-allowed"));
    }
    assert!(st.draft.is_none());
    assert_eq!(model.runners, before);
}

#[test]
fn adding_a_runner_asks_the_host_for_the_form_and_a_full_list_says_so() {
    let (mut model, mut stage) = world();
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::AddRunner);
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::AddServer(ServerRole::Runner))]));
    stage.limits.runners = 3;
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::AddRunner);
    assert_eq!((shape(&cmds), said_key(&cmds)), (vec!["notice"], Some("azworkspace-limit-runners")));
}

#[test]
fn a_secret_name_typed_is_put_into_the_list_and_a_name_in_the_list_is_refused() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    let sheet = RunnerSheet::Secret { rename: None };
    st.drafts.secret = "RELEASE_SIGNING_KEY".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert_eq!(model.runners.secrets.len(), 5);
    assert!(st.drafts.secret.is_empty());
    st.drafts.secret = "pages_DEPLOY_key".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(said_key(&cmds), Some("azworkspace-runners-secret-exists"));
    assert_eq!(st.drafts.secret, "pages_DEPLOY_key", "what was typed stays");
    assert_eq!(shape(&go(&mut st, &mut model, &stage, None, RunnersAct::SaveSecret)), Vec::<&str>::new(), "no sheet is open");
}

#[test]
fn a_text_that_looks_like_a_secret_is_refused_cleared_and_never_repeated() {
    let token = "ghp_ExampleOnlyNotARealToken0123456789";
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = token.to_string();
    assert!(!format!("{st:?}").contains("ghp_"));
    let cmds = go(&mut st, &mut model, &stage, Some(&RunnerSheet::Secret { rename: None }), RunnersAct::SaveSecret);
    assert_eq!(said_key(&cmds), Some("azworkspace-runners-looks-like-value"));
    assert!(st.drafts.secret.is_empty(), "the text does not stay in memory");
    assert!(!format!("{:?}", said(&cmds)).contains(token), "the refusal does not repeat the text");
}

#[test]
fn a_name_is_renamed_and_removed() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    let id = model.runners.secrets[1].id.clone();
    let sheet = RunnerSheet::Secret { rename: Some(id.clone()) };
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Sheet(sheet.clone()));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert_eq!(st.drafts.secret, "REGISTRY_TOKEN", "the form starts with the name");
    st.drafts.secret = "REGISTRY_KEY".to_string();
    go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(secret_name(&model, &id), "REGISTRY_KEY");
    assert_eq!(shape(&go(&mut st, &mut model, &stage, None, RunnersAct::RemoveSecret(id.clone()))), ["quiet", "save", "close"]);
    assert_eq!(secret_name(&model, &id), id, "the name of what is gone is its id");
}
