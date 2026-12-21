use azworkspace_core::networks_sample::sample_world;

use super::*;
use crate::screen::Stage;

fn model() -> Workspace {
    sample_world().0
}

fn stage(model: &Workspace) -> Stage {
    let owner = model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).unwrap();
    Stage::new(&owner.address())
}

fn job(cmds: &[Cmd]) -> Option<Job> {
    cmds.iter().find_map(|cmd| if let screen::Cmd::Out(Out::Job { job, .. }) = cmd { Some(job.clone()) } else { None })
}

#[test]
fn only_a_page_that_own_servers_serve_is_watched() {
    let model = model();
    let all = sites(&model);
    assert!(!all.is_empty());
    assert!(all.iter().all(|site| model.page(&site.page).unwrap().mode == PageMode::Proxy && !site.network.is_empty() && site.host.contains('.')));
    assert!(sites(&Workspace::default()).is_empty());
}

#[test]
fn a_look_fills_the_day_and_the_next_one_waits_a_minute() {
    let (model, mut st) = (model(), SiteUi::default());
    let stage = stage(&model);
    assert!(due(&st, &model, &stage.facts()));
    let cmds = update(&mut st, &model, &stage.facts(), SiteAct::Look);
    assert!(!due(&st, &model, &stage.facts()), "it is asked once, also when no answer comes");
    apply(&mut st, &model, run(job(&cmds).unwrap()));
    let host = st.shown(&model).unwrap().host;
    assert_eq!(st.days[&host].servers.len(), 2);
    let mut later = stage.facts();
    later.now += LOOK_EVERY;
    assert!(due(&st, &model, &later));
}

#[test]
fn a_server_that_is_down_leaves_the_last_numbers_and_says_why() {
    let (model, mut st) = (model(), SiteUi::default());
    let host = st.shown(&model).unwrap().host;
    st.days.insert(host.clone(), SiteDay::sample(&host, 1_800_000_000, false));
    apply(&mut st, &model, Answer::Day { host: host.clone(), result: Err(Words::new("azworkspace-pages-backend-unreachable")) });
    assert!(st.days.contains_key(&host) && st.problem.contains_key(&host));
    apply(&mut st, &model, Answer::Day { host: host.clone(), result: Ok(SiteDay::default()) });
    assert!(!st.problem.contains_key(&host));
}

#[test]
fn an_answer_for_another_site_does_not_fill_the_open_one() {
    let (model, mut st) = (model(), SiteUi::default());
    st.adv.open = true;
    let answer = AdvAnswer { held: Ok(crate::ws_advdb::Held::default()), tell: None };
    apply(&mut st, &model, Answer::Adv { host: "elsewhere.example".to_string(), answer: Box::new(answer) });
    assert!(st.adv.held.is_none());
}
