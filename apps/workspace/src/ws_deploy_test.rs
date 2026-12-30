//! The screen of the calls to the machines on its own: no window, only the model, the facts of a stand-in world, the stand-in
//! machines and the commands it answers with.

use std::sync::Arc;

use azworkspace_core::{
    networks_sample::sample_world,
    pages_backend::{PagesBackend, PagesError},
    pages_backend_fake::{FakePages, Health},
};

use super::*;
use crate::screen::Stage;

/// The sample with two networks of pages, the stand-in machines that match it (all of them up) and a person who acts.
fn world() -> (Workspace, Stage, Arc<FakePages>) {
    let (model, machines) = sample_world();
    machines.set_health("pages-vm-2", Health::Up);
    let machines = Arc::new(machines);
    let mut stage = Stage::new("anna@example.org");
    stage.backends.pages = machines.clone();
    (model, stage, machines)
}

fn page(model: &Workspace, name: &str) -> String {
    model.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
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
            Cmd::Out(Out::Job { .. }) => "job",
            Cmd::Out(Out::Quietly(_)) => "quietly",
            Cmd::Out(Out::Page(_)) => "page",
            Cmd::Out(Out::NewPage { .. }) => "new-page",
            Cmd::Out(Out::NewSite { .. }) => "new-site",
            Cmd::Out(Out::From { .. }) => "from",
            Cmd::Out(Out::Gone { .. }) => "gone",
            Cmd::Out(Out::RollOut { .. }) => "roll-out",
        })
        .collect()
}

fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

/// The job a list of commands asked for.
fn job_of(cmds: Vec<Cmd>) -> Option<(&'static str, Job)> {
    cmds.into_iter().find_map(|cmd| match cmd {
        Cmd::Out(Out::Job { busy, job }) => Some((busy, job)),
        _ => None,
    })
}

#[test]
fn a_person_who_may_not_change_the_pages_opens_no_sheet_and_asks_for_no_call() {
    let (mut model, mut stage, _machines) = world();
    stage.actor = "ben@example.org".to_string();
    let company = page(&model, "Company site");
    let mut st = DeployUi::default();
    for sheet in [
        DeploySheet::Deploy { page: company.clone() },
        DeploySheet::Rollout { page: company.clone() },
        DeploySheet::RollBack { page: company.clone() },
        DeploySheet::Preview { page: company.clone() },
    ] {
        let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(sheet));
        assert_eq!(shape(&cmds), ["notice"]);
        assert_eq!(said(&cmds), Some("azworkspace-pages-not-allowed"));
    }
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::EndPreviews(company));
    assert_eq!(said(&cmds), Some("azworkspace-pages-not-allowed"));
    assert!(job_of(cmds).is_none());
    assert_eq!(why_not(&model, &stage.facts(), &page(&model, "Company site")), Some("azworkspace-pages-not-allowed"));
}

#[test]
fn a_sheet_opens_with_its_choices_at_their_start_and_the_cursor_nowhere() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let mut st = DeployUi::default();
    st.percent = 90;
    st.minutes = 15;
    st.drafts.path = "left over".to_string();
    st.paths.insert(docs.clone(), "/work/docs".to_string());
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(DeploySheet::Deploy { page: docs.clone() }));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert_eq!(st.drafts.path, "/work/docs", "the form starts with the folder of the last time");
    assert_eq!(st.source, SourceKind::Folder);
    assert!(st.staged);
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(DeploySheet::Rollout { page: docs.clone() }));
    assert_eq!(st.percent, 25);
    assert_eq!(st.version, default_version(&model, &docs));
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(DeploySheet::Preview { page: docs }));
    assert_eq!(st.minutes, DEFAULT_MINUTES);
}

#[test]
fn a_form_without_a_folder_stays_open_with_words_and_asks_for_no_call() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let sheet = DeploySheet::Deploy { page: docs };
    let mut st = DeployUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Deploy);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-deploy-path-empty"));
    assert!(st.paths.is_empty(), "a form that was refused is not remembered");
}

#[test]
fn a_filled_form_asks_for_one_job_and_the_sheet_goes_back_on_a_phone_only() {
    let (mut model, mut stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let sheet = DeploySheet::Deploy { page: docs.clone() };
    let mut st = DeployUi::default();
    st.drafts.path = "  /work/docs/out ".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Enter);
    assert_eq!(shape(&cmds), ["quiet", "job", "close"]);
    assert_eq!(st.paths.get(&docs).map(String::as_str), Some("/work/docs/out"));
    let (busy, _job) = job_of(cmds).expect("a job");
    assert_eq!(busy, "azworkspace-busy-pages-deploy");
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Deploy);
    assert_eq!(shape(&cmds), ["quiet", "job", "page"]);
    assert!(matches!(cmds.last(), Some(Cmd::Out(Out::Page(id))) if *id == docs));
}

#[test]
fn what_is_made_smaller_is_read_from_the_folder_and_only_a_change_goes_into_the_deploy() {
    let (mut model, stage, _machines) = world();
    let sheet = DeploySheet::Deploy { page: page(&model, "Documentation") };
    let mut st = DeployUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Advanced);
    assert_eq!(said(&cmds), Some("azworkspace-pages-deploy-path-empty"));
    st.drafts.path = " /work/docs/out ".to_string();
    let looked = st.looked_at;
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Advanced);
    let (busy, job) = job_of(cmds).expect("a job");
    assert_eq!(busy, "azworkspace-busy-pages-folder");
    assert!(apply(&mut st, &mut model, &stage.facts(), run(job)).is_empty());
    assert_eq!(st.looked_at, looked, "it was no look at the machines");
    assert_eq!(st.advanced.of("/work/docs/out"), Some(&Smaller::ALL[..]));
    let has_flag = |st: &DeployUi| commands(st, &model, &stage.facts(), &sheet).iter().any(|line| line.contains("--optimize"));
    assert!(!has_flag(&st), "what the file says already is not said again");
    let (mut other, facts) = (model.clone(), stage.facts());
    update(&mut st, &mut other, &facts, Some(&sheet), DeployAct::Smaller(Smaller::Pictures, false));
    let lines = commands(&st, &model, &facts, &sheet);
    assert!(!lines.is_empty() && lines.iter().all(|line| line.ends_with(" --optimize texts,copies")), "{lines:?}");
    st.drafts.path = "/work/other".to_string();
    assert!(st.advanced.of("/work/other").is_none() && !has_flag(&st), "another folder has a file of its own");
    st.drafts.path = "/work/docs/out".to_string();
    update(&mut st, &mut other, &facts, Some(&sheet), DeployAct::Smaller(Smaller::Pictures, true));
    assert!(!has_flag(&st), "a choice that is taken back is no change");
}

#[test]
fn the_job_runs_on_the_machines_and_its_answer_puts_the_version_into_the_model() {
    let (mut model, stage, machines) = world();
    let docs = page(&model, "Documentation");
    let sheet = DeploySheet::Deploy { page: docs.clone() };
    let mut st = DeployUi::default();
    st.drafts.path = "/work/docs/out".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Deploy);
    let (_, job) = job_of(cmds).expect("a job");
    let answer = run(job);
    let calls = machines.calls();
    assert!(calls.iter().any(|c| c.starts_with("deploy docs.example.org v4 to main (folder)")), "{calls:?}");
    let cmds = apply(&mut st, &mut model, &stage.facts(), answer);
    assert_eq!(said(&cmds), Some("azworkspace-pages-done-deploy"));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Save)));
    let found = model.page(&docs).expect("the page");
    assert_eq!(found.versions.last().map(|v| v.label.as_str()), Some("v4"));
    assert!(!found.follow_newest, "the mode that holds the newest back is noted");
    assert_eq!(found.live.as_deref(), Some("v3"));
}

#[test]
fn a_refusal_of_the_machines_is_said_in_words_and_logged() {
    let (mut model, stage, machines) = world();
    let company = page(&model, "Company site");
    let before = model.page(&company).expect("the page").clone();
    machines.fail_next(azworkspace_core::pages_backend::PagesError::Unreachable);
    let sheet = DeploySheet::Rollout { page: company.clone() };
    let mut st = DeployUi::default();
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(sheet.clone()));
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Rollout);
    let (_, job) = job_of(cmds).expect("a job");
    let cmds = apply(&mut st, &mut model, &stage.facts(), run(job));
    assert_eq!(said(&cmds), Some("azworkspace-pages-backend-unreachable"));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Log(_, words) if words.key == "azworkspace-pages-backend-unreachable")));
    let found = model.page(&company).expect("the page");
    assert_eq!(found.history.len(), before.history.len(), "a rollout that was refused is not in the history");
}

#[test]
fn a_preview_link_is_shown_in_its_sheet_and_forgotten_when_it_is_left() {
    let (mut model, stage, _machines) = world();
    let company = page(&model, "Company site");
    let sheet = DeploySheet::Preview { page: company.clone() };
    let mut st = DeployUi::default();
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(sheet.clone()));
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Preview);
    assert_eq!(shape(&cmds), ["quiet", "job"], "the sheet stays open while the link is made");
    let (_, job) = job_of(cmds).expect("a job");
    let cmds = apply(&mut st, &mut model, &stage.facts(), run(job));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Open(DeploySheet::Links { page }) if *page == company)), "the links are shown in a sheet of their own");
    assert!(!st.shown.is_empty());
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::CopyLink(0));
    assert!(matches!(cmds.as_slice(), [Cmd::CopySecret(text)] if text.starts_with("https://www.example.org/?azp-preview=")), "the link goes to the clipboard");
    assert!(update(&mut st, &mut model, &stage.facts(), None, DeployAct::CopyLink(7)).is_empty(), "a number that is no link copies nothing");
    assert!(!format!("{st:?}").contains("azp-preview"), "no Debug output holds the link");
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Back(None));
    assert_eq!(shape(&cmds), ["close"]);
    assert!(st.shown.is_empty());
}

#[test]
fn the_choices_stay_inside_what_the_model_takes() {
    let (mut model, stage, _machines) = world();
    let mut st = DeployUi::default();
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Percent(250));
    assert_eq!(st.percent, 100);
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Percent(0));
    assert_eq!(st.percent, 1);
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Minutes(1));
    assert_eq!(st.minutes, PREVIEW_MINUTES.0);
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Minutes(u32::MAX));
    assert_eq!(st.minutes, PREVIEW_MINUTES.1);
}

#[test]
fn a_look_asks_for_a_job_when_a_network_has_a_machine_and_says_so_when_none_has() {
    let (mut model, stage, _machines) = world();
    let mut st = DeployUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Look);
    assert_eq!(shape(&cmds), ["job"]);
    assert_eq!(st.looked_at, Stage::NOW);
    let mut bare = azworkspace_core::pages_sample::sample_with_pages();
    let cmds = update(&mut DeployUi::default(), &mut bare, &stage.facts(), None, DeployAct::Look);
    assert_eq!(said(&cmds), Some("azworkspace-pages-look-none"));
}

#[test]
fn the_timer_looks_once_a_minute_and_only_while_all_is_calm() {
    let (model, stage, _machines) = world();
    let mut st = DeployUi::default();
    assert_eq!(due(&st, &model, &stage.facts()), Some(DeployAct::Look));
    st.looked_at = Stage::NOW - LOOK_EVERY_SECS + 1;
    assert_eq!(due(&st, &model, &stage.facts()), None);
    st.looked_at = Stage::NOW - LOOK_EVERY_SECS;
    assert_eq!(due(&st, &model, &stage.facts()), Some(DeployAct::Look));
    let mut facts = stage.facts();
    facts.calm = false;
    assert_eq!(due(&st, &model, &facts), None, "not while something else is going on");
    let bare = azworkspace_core::pages_sample::sample_with_pages();
    assert_eq!(due(&st, &bare, &stage.facts()), None, "nothing to look at without a machine");
}

/// What the machines of `main` say now.
fn reads_of(machines: &FakePages) -> Vec<NetworkRead> {
    vec![NetworkRead { network: "main".to_string(), sites: machines.read_sites("main").expect("the sites") }]
}

/// How many notifications a look at `at` asks for.
fn told(st: &mut DeployUi, model: &Workspace, reads: &[NetworkRead], at: u64) -> usize {
    let mut cmds = Vec::new();
    update_silence(st, model, reads, at, &mut cmds);
    cmds.iter().filter(|c| matches!(c, Cmd::Notify(_))).count()
}

#[test]
fn a_machine_that_is_silent_for_two_minutes_is_told_once_and_forgotten_when_it_answers() {
    let (model, _stage, machines) = world();
    machines.set_health("pages-vm-2", Health::Down);
    let mut st = DeployUi::default();
    let down = reads_of(&machines);
    assert_eq!(told(&mut st, &model, &down, 1_000), 0, "not yet");
    assert_eq!(told(&mut st, &model, &down, 1_000 + SILENT_SECS - 1), 0);
    assert_eq!(told(&mut st, &model, &down, 1_000 + SILENT_SECS), 1);
    assert_eq!(told(&mut st, &model, &down, 1_000 + 10 * SILENT_SECS), 0, "once for each stretch of silence");
    st.looked_at = 1_000 + 180;
    let found = lines(&st, &model);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].level, Level::Fail);
    assert_eq!(found[0].words.get("minutes"), Some("3"));
    assert!(matches!(&found[0].place, Place::Server(_)));
    machines.set_health("pages-vm-2", Health::Up);
    let up = reads_of(&machines);
    assert_eq!(told(&mut st, &model, &up, 5_000), 0);
    assert!(st.silent.is_empty());
    assert!(lines(&st, &model).is_empty());
    machines.set_health("pages-vm-2", Health::Down);
    let down = reads_of(&machines);
    assert_eq!(told(&mut st, &model, &down, 6_000), 0);
    assert_eq!(told(&mut st, &model, &down, 6_000 + SILENT_SECS), 1, "a new stretch of silence is told again");
}

#[test]
fn a_silent_machine_in_less_than_two_minutes_has_no_line() {
    let (model, _stage, machines) = world();
    machines.set_health("pages-vm-2", Health::Down);
    let mut st = DeployUi::default();
    told(&mut st, &model, &reads_of(&machines), 1_000);
    st.looked_at = 1_000 + SILENT_SECS - 1;
    assert!(lines(&st, &model).is_empty());
}

#[test]
fn the_notification_of_a_silent_machine_holds_words_and_no_address() {
    let (model, _stage, machines) = world();
    machines.set_health("pages-vm-2", Health::Down);
    let reads = reads_of(&machines);
    let mut st = DeployUi::default();
    let mut cmds = Vec::new();
    update_silence(&mut st, &model, &reads, 1_000, &mut cmds);
    update_silence(&mut st, &model, &reads, 1_000 + SILENT_SECS, &mut cmds);
    let notice = cmds.iter().find_map(|c| if let Cmd::Notify(n) = c { Some(n) } else { None }).expect("a notification");
    assert_eq!(notice.id, "azworkspace-silent-pages-vm-2");
    assert_eq!(notice.body.get("minutes"), Some("2"));
    assert!(!notice.body.get("name").unwrap_or_default().is_empty());
}

#[test]
fn a_network_is_made_to_match_by_a_job_for_pages_networks_only() {
    let (model, stage, _machines) = world();
    let main = model.networks_of_kind(azworkspace_core::networks::NetworkKind::Pages).iter().find(|n| n.name == "main").map(|n| n.id.clone()).expect("main");
    let runners = model.networks_of_kind(azworkspace_core::networks::NetworkKind::Runners)[0].id.clone();
    assert!(sync_job(&model, &stage.backends, &main, MemberChange::Made).is_some());
    assert!(sync_job(&model, &stage.backends, &runners, MemberChange::Made).is_none(), "the mesh of the runners is made by the programs themselves");
    assert!(sync_job(&model, &stage.backends, "net-gone", MemberChange::Made).is_none());
}

#[test]
fn a_change_that_another_computer_made_is_shown_and_said_and_not_undone() {
    let (mut model, stage, machines) = world();
    let main = model.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == "main").map(|n| n.id.clone()).expect("main");
    let sync = model.network_sync(&main).expect("main");
    let gone = sync.members[0].clone();
    machines.sync_network(&sync, &MemberChange::Left(gone.clone())).expect("the other computer took it out");
    let answer = run(sync_job(&model, &stage.backends, &main, MemberChange::Made).expect("a job"));
    let cmds = apply(&mut DeployUi::default(), &mut model, &stage.facts(), answer);
    assert!(!model.network_sync(&main).expect("main").members.contains(&gone));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Notice(Some(words)) if words.key == "azworkspace-networks-learned-left")));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Save)));
}

/// While no server answers a removal waits on this computer. The server keeps its access, so the window goes on showing it, and says what it waits for.
#[test]
fn a_removal_that_no_machine_heard_of_is_not_shown_as_done() {
    let (mut model, stage, machines) = world();
    let f = stage.facts();
    let main = model.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == "main").map(|n| n.id.clone()).expect("main");
    let shown = |model: &Workspace| model.network_sync(&main).expect("main").members;
    let everybody = |health: Health| shown(&sample_world().0).iter().for_each(|proxy| machines.set_health(proxy, health));
    let server = model.network(&main).expect("main").members[0].clone();
    let take_out = |model: &mut Workspace| {
        let gone = model.set_network_member(&PagesCtx { actor: f.actor, today: f.today, limits: f.limits }, &main, &server, false).expect("allowed").expect("a change");
        assert!(!shown(model).contains(&gone));
        let answer = run(sync_job(model, &stage.backends, &main, MemberChange::Left(gone.clone())).expect("a job"));
        (gone, apply(&mut DeployUi::default(), model, &f, answer))
    };
    everybody(Health::Down);
    let (gone, cmds) = take_out(&mut model);
    assert_eq!((said(&cmds), model.network(&main).expect("main").sent), (Some("azworkspace-networks-unsent-silent"), Sent::NotYet(NotYet::Silent)));
    assert!(shown(&model).contains(&gone), "it still has its access");
    // the activity log lists the servers that did not get the change
    let logged: Vec<&str> = cmds.iter().filter_map(|cmd| if let Cmd::Log(_, words) = cmd { Some(words.key.as_str()) } else { None }).collect();
    assert_eq!(logged, ["azworkspace-pages-delivery-missed"]);
    let line = |model: &Workspace| crate::ws_lines::lines(model, 0).into_iter().find(|line| line.id == format!("network:{main}:unsent"));
    let found = line(&model).expect("a line to look at");
    assert_eq!((found.source.as_str(), found.fix, found.place), ("main", Some(azworkspace_core::checks::Fix::SendAgain), crate::ws_lines::Place::Network(main.clone())));
    // they answer again, and nobody sent it yet
    everybody(Health::Up);
    let looked = run(look_job(&model, &stage.backends).expect("a look"));
    apply(&mut DeployUi::default(), &mut model, &f, looked);
    assert_eq!(line(&model).expect("it still waits").words.key, "azworkspace-networks-unsent");
    let (gone, cmds) = take_out(&mut model);
    assert_eq!((said(&cmds), line(&model)), (None, None));
    assert!(!shown(&model).contains(&gone));
}

#[test]
fn the_commands_of_a_sheet_show_a_placeholder_until_the_form_is_filled() {
    let (model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let sheet = DeploySheet::Deploy { page: docs };
    let mut st = DeployUi::default();
    let lines = commands(&st, &model, &stage.facts(), &sheet);
    assert!(!lines.is_empty());
    assert!(lines.iter().all(|l| l.contains("FOLDER")), "{lines:?}");
    st.source = SourceKind::Sdt;
    assert!(commands(&st, &model, &stage.facts(), &sheet).iter().all(|l| l.contains("FILE")));
    st.drafts.path = "/work/out".to_string();
    assert!(commands(&st, &model, &stage.facts(), &sheet).iter().all(|l| l.contains("/work/out")));
}

#[test]
fn every_sheet_has_a_name_for_the_state_op() {
    let p = || "p".to_string();
    assert_eq!(name(&DeploySheet::Deploy { page: p() }), "deploy");
    assert_eq!(name(&DeploySheet::Into { folder: p() }), "deploy-into");
    assert_eq!(DeploySheet::Into { folder: p() }.page(), "", "the folder is no page");
    assert_eq!(name(&DeploySheet::Rollout { page: p() }), "rollout");
    assert_eq!(name(&DeploySheet::RollBack { page: p() }), "rollback");
    assert_eq!(name(&DeploySheet::Preview { page: p() }), "preview");
    assert_eq!(name(&DeploySheet::Links { page: p() }), "preview-links");
    assert_eq!(name(&DeploySheet::Memory { network: p() }), "memory");
    assert_eq!(DeploySheet::Memory { network: p() }.page(), "");
}

#[test]
fn a_folder_of_another_program_goes_to_the_page_that_the_person_chooses_and_the_next_time_to_the_same_one() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let mut st = DeployUi::default();
    let folder = "/home/anna/docs".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Folder(folder.clone()));
    let Some(Cmd::Open(sheet)) = cmds.last() else { panic!("{:?}", shape(&cmds)) };
    assert_eq!(*sheet, DeploySheet::Into { folder: folder.clone() });
    assert!(pages_that_take(&model, &stage.facts()).contains(&docs));
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(sheet), DeployAct::Form { page: docs.clone(), folder: folder.clone() });
    let Some(Cmd::Open(form)) = cmds.last() else { panic!("{:?}", shape(&cmds)) };
    assert_eq!((form, st.drafts.path.as_str(), st.source), (&DeploySheet::Deploy { page: docs.clone() }, folder.as_str(), SourceKind::Folder));
    // it was deployed: the next time nobody is asked
    st.paths.insert(docs.clone(), folder.clone());
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Folder(folder.clone()));
    assert!(matches!(cmds.last(), Some(Cmd::Open(DeploySheet::Deploy { page })) if *page == docs));
    assert_eq!(st.drafts.path, folder);
    // two pages came from it: the person says which one is meant
    st.paths.insert(page(&model, "Company site"), folder.clone());
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Folder(folder));
    assert!(matches!(cmds.last(), Some(Cmd::Open(DeploySheet::Into { .. }))), "{:?}", shape(&cmds));
}

/// "Roll out to 5 %" of AzDrive: the same form, and then the one with the share. A version that everybody has already needs none.
#[test]
fn a_folder_that_is_rolled_out_goes_to_the_servers_first_and_then_asks_for_the_share() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let folder = "/home/anna/docs".to_string();
    let goes = |model: &mut Workspace, waits: bool| {
        let mut st = DeployUi::default();
        st.paths.insert(docs.clone(), format!("{folder}/"));
        let cmds = update(&mut st, model, &stage.facts(), None, DeployAct::RollOutFolder(folder.clone()));
        let Some(Cmd::Open(form)) = cmds.last() else { panic!("{:?}", shape(&cmds)) };
        let form = form.clone();
        assert_eq!((&form, &st.after), (&DeploySheet::Deploy { page: docs.clone() }, &After::RollOut { page: docs.clone() }));
        update(&mut st, model, &stage.facts(), Some(&form), DeployAct::Staged(waits));
        let (_, job) = job_of(update(&mut st, model, &stage.facts(), Some(&form), DeployAct::Deploy)).expect("a call");
        let cmds = apply(&mut st, model, &stage.facts(), run(job));
        assert_eq!(st.after, After::Nothing);
        assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::From { page, folder: from }) if *page == docs && *from == folder)), "{:?}", shape(&cmds));
        cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::RollOut { page }) if *page == docs))
    };
    assert!(goes(&mut model, true));
    assert!(!goes(&mut model, false), "everybody has it");
}

#[test]
fn another_form_forgets_that_a_version_was_to_be_rolled_out() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let mut st = DeployUi { after: After::RollOut { page: docs.clone() }, ..DeployUi::default() };
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(DeploySheet::Deploy { page: docs }));
    assert_eq!(st.after, After::Nothing);
}

/// What the look at `folder` leads to.
fn after_the_look(st: &mut DeployUi, model: &mut Workspace, stage: &Stage, cmds: Vec<Cmd>) -> Vec<Cmd> {
    let look = cmds.into_iter().find_map(|cmd| match cmd {
        Cmd::Out(Out::Quietly(job)) => Some(job),
        _ => None,
    });
    apply(st, model, &stage.facts(), run(look.expect("a look")))
}

#[test]
fn a_folder_gets_a_page_of_its_own_where_there_is_none_and_nothing_without_a_server_or_a_right() {
    let (mut model, mut stage, _machines) = world();
    let folder = || "/home/anna/docs".to_string();
    let mut st = DeployUi::default();
    let into = |st: &mut DeployUi, model: &mut Workspace, folder: &str| {
        let cmds = update(st, model, &stage.facts(), Some(&DeploySheet::Into { folder: folder.to_string() }), DeployAct::NewPage(folder.to_string()));
        assert_eq!(shape(&cmds), ["quiet", "quietly"], "a look says which form it is");
        after_the_look(st, model, &stage, cmds)
    };
    let cmds = into(&mut st, &mut model, "/home/anna/docs");
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::NewPage { folder, address: None })] if folder == "/home/anna/docs"));
    let cmds = into(&mut st, &mut model, "/home/anna/named");
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::NewPage { address: Some(address), .. })] if address == "www.kestrel.test"));
    let cmds = into(&mut st, &mut model, "/home/anna/wordpress");
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::NewSite { setup, .. })] if setup.title == "Kestrel"));
    let cmds = into(&mut st, &mut model, "/home/anna/gone");
    assert_eq!((shape(&cmds).last(), st.new_page.as_ref()), (Some(&"notice"), None));
    let mut none = model.clone();
    none.pages.list.clear();
    let cmds = update(&mut st, &mut none, &stage.facts(), None, DeployAct::Folder(folder()));
    assert_eq!(shape(&after_the_look(&mut st, &mut none, &stage, cmds)), ["new-page"]);
    let mut bare = Workspace { people: model.people.clone(), ..Workspace::default() };
    let cmds = update(&mut st, &mut bare, &stage.facts(), None, DeployAct::Folder(folder()));
    assert_eq!((shape(&cmds), said(&cmds)), (vec!["notice"], Some("azworkspace-file-no-servers")));
    stage.actor = "clara@example.org".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Folder(folder()));
    assert_eq!((shape(&cmds), said(&cmds)), (vec!["notice"], Some("azworkspace-pages-not-allowed")));
}

#[test]
fn a_page_that_takes_no_version_says_why_and_its_form_does_not_open() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    for listed in &mut model.pages.list {
        listed.networks.clear();
    }
    let mut st = DeployUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Form { page: docs, folder: "/home/anna/docs".to_string() });
    assert_eq!((shape(&cmds), said(&cmds)), (vec!["close", "notice"], Some("azworkspace-pages-rollout-needs-network")));
}

/// Opens the form of a page with `path` in it and lets the timer look at the folder.
fn looked(st: &mut DeployUi, model: &mut Workspace, stage: &Stage, path: &str) -> DeploySheet {
    st.paths.clear();
    let sheet = DeploySheet::Deploy { page: page(model, "Documentation") };
    update(st, model, &stage.facts(), None, DeployAct::Sheet(sheet.clone()));
    assert_eq!(folder_due(st, Some(&sheet)), None, "an empty form");
    st.drafts.set(DeployField::Path, path);
    assert_eq!(folder_due(st, None), None, "the form is closed");
    let act = folder_due(st, Some(&sheet)).expect("a look at the folder");
    let cmds = update(st, model, &stage.facts(), Some(&sheet), act);
    assert_eq!(shape(&cmds), ["quietly"]);
    assert_eq!(folder_due(st, Some(&sheet)), None, "one look for each path");
    let Some(Cmd::Out(Out::Quietly(job))) = cmds.into_iter().next() else { panic!("no job") };
    assert_eq!(job.kind(), Kind::Looks, "it holds no window, and a sign-out loses nothing");
    let before = st.looked_at;
    assert!(apply(st, model, &stage.facts(), run(job)).is_empty());
    assert_eq!(st.looked_at, before, "no machine was looked at");
    sheet
}

/// What Deploy says with the form as it stands: the words of a refusal, or the command that runs.
fn pressed(st: &mut DeployUi, model: &mut Workspace, stage: &Stage, sheet: &DeploySheet) -> String {
    let line = commands(st, model, &stage.facts(), sheet).remove(0);
    let cmds = update(st, model, &stage.facts(), Some(sheet), DeployAct::Deploy);
    said(&cmds).map_or(line, str::to_string)
}

#[test]
fn the_framework_of_a_folder_is_found_and_the_person_can_change_it_and_its_output_folder() {
    let (mut model, stage, _machines) = world();
    let mut st = DeployUi::default();
    let sheet = looked(&mut st, &mut model, &stage, " /work/astro ");
    assert_eq!((st.framework(), st.chosen_site(), st.drafts.output.as_str()), (Some(Framework::Astro), Some(0), "dist"));
    st.drafts.set(DeployField::Output, "out");
    assert!(pressed(&mut st, &mut model, &stage, &sheet).contains("azproxy deploy /work/astro ") && commands(&st, &model, &stage.facts(), &sheet)[0].ends_with("--framework astro --output out"));
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Made(Made::By(Framework::Hugo)));
    assert_eq!((st.framework(), st.chosen_site(), st.drafts.output.as_str()), (Some(Framework::Hugo), None, "public"));
    st.drafts.set(DeployField::Output, " ");
    assert_eq!(pressed(&mut st, &mut model, &stage, &sheet), "azworkspace-pages-deploy-output-empty");
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Made(Made::By(Framework::Hono)));
    assert_eq!(pressed(&mut st, &mut model, &stage, &sheet), "azworkspace-pages-deploy-framework-none");
    // Another path: what was found and chosen is not about it.
    st.drafts.set(DeployField::Path, "/work/site");
    assert_eq!(st.framework(), None);
    assert!(commands(&st, &model, &stage.facts(), &sheet)[0].starts_with("azproxy deploy /work/site --network"));
    assert_eq!(folder_due(&st, Some(&sheet)), Some(DeployAct::LookFolder));
}

#[test]
fn a_project_that_is_not_built_can_get_its_workflow_and_no_machine_is_asked() {
    let (mut model, stage, _machines) = world();
    let mut st = DeployUi::default();
    let sheet = looked(&mut st, &mut model, &stage, "/work/astro");
    assert!(!st.can_have_a_workflow(), "its pages are made");
    let sheet_new = looked(&mut st, &mut model, &stage, "/work/new-astro");
    assert_eq!(sheet, sheet_new);
    assert!(st.can_have_a_workflow());
    let looked_at = st.looked_at;
    let (_, job) = job_of(update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Workflow)).expect("a job");
    assert_eq!(job.kind(), Kind::Changes, "a person asked for it: a sign-out says that it was not done");
    let cmds = apply(&mut st, &mut model, &stage.facts(), run(job));
    assert_eq!(said(&cmds), Some("azworkspace-pages-done-workflow"));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Log(_, words) if words.key == "azworkspace-log-azproxy")), "a rule that is not used is said");
    assert_eq!((st.looked_at, folder_due(&st, Some(&sheet))), (looked_at, Some(DeployAct::LookFolder)));
    // a project with an azproxy.json, whose framework azproxy finds by itself
    looked(&mut st, &mut model, &stage, "/work/source");
    assert!(st.can_have_a_workflow());
    let (_, job) = job_of(update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Workflow)).expect("a job");
    let Call::Workflow { plan, .. } = &job.call else { panic!("another call") };
    assert!(plan.framework.is_none() && plan.output == OutputFolder::NotSaid, "{plan:?}");
    // azci has no Hugo, and finished pages need no build
    for framework in [Framework::Hugo, Framework::StaticHtml] {
        looked(&mut st, &mut model, &stage, "/work/other");
        update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Made(Made::By(framework)));
        assert!(!st.can_have_a_workflow(), "{framework:?}");
    }
}

#[test]
fn what_azproxy_said_before_a_deploy_failed_is_in_the_activity_list() {
    let mut got = Collected::new();
    assert!(got.take(Ok(Delivery { notes: vec!["of the first".to_string()], ..Delivery::default() })));
    assert!(!got.take(Err(PagesError::Unreachable.with_notes(vec!["/shop is not used".to_string()]))));
    assert_eq!(got.notes, ["of the first", "/shop is not used"]);
    let (mut model, stage, _machines) = world();
    let answer = Answer { notes: got.notes.clone(), result: got.finish(), ..Answer::new(What::Deploy, None, 7) };
    let cmds = apply(&mut DeployUi::default(), &mut model, &stage.facts(), answer);
    assert_eq!(cmds.iter().filter(|cmd| matches!(cmd, Cmd::Log(_, words) if words.key == "azworkspace-log-azproxy")).count(), 2);
    assert_eq!(said(&cmds), Some("azworkspace-pages-backend-unreachable"));
}

#[test]
fn a_folder_with_several_sites_or_with_none_asks_for_what_is_missing_and_php_is_packed() {
    let (mut model, stage, _machines) = world();
    let mut st = DeployUi::default();
    let sheet = looked(&mut st, &mut model, &stage, "/work/two");
    assert_eq!((st.sites().len(), st.framework()), (2, None));
    assert_eq!(pressed(&mut st, &mut model, &stage, &sheet), "azworkspace-pages-deploy-framework-empty");
    update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Made(Made::Site(1)));
    assert!(pressed(&mut st, &mut model, &stage, &sheet).contains("--framework mkdocs --output docs/site"));
    let sheet = looked(&mut st, &mut model, &stage, "/work/other");
    assert_eq!(pressed(&mut st, &mut model, &stage, &sheet), "azworkspace-pages-deploy-framework-empty");
    let sheet = looked(&mut st, &mut model, &stage, "/work/php");
    assert!(pressed(&mut st, &mut model, &stage, &sheet).starts_with("azproxy package /work/php --site "));
    for path in ["/work/site", "/work/gone"] {
        let sheet = looked(&mut st, &mut model, &stage, path);
        assert!(st.framework().is_none() && pressed(&mut st, &mut model, &stage, &sheet).starts_with(&format!("azproxy deploy {path} --network")), "{path}");
    }
}

#[test]
fn pin_and_memory_actions_run_jobs_and_update_model() {
    let (mut model, stage, _machines) = world();
    let docs = page(&model, "Documentation");
    let net_id = model.networks_of_kind(azworkspace_core::networks::NetworkKind::Pages)[0].id.clone();
    let mut st = DeployUi::default();

    let cmds = update(&mut st, &mut model, &stage.facts(), None, DeployAct::Pin { page: docs.clone(), pinned: true });
    let (_, job) = job_of(cmds).expect("pin job");
    let cmds = apply(&mut st, &mut model, &stage.facts(), run(job));
    assert!(model.page(&docs).unwrap().pin_in_memory);
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Save)));

    let sheet = DeploySheet::Memory { network: net_id.clone() };
    update(&mut st, &mut model, &stage.facts(), None, DeployAct::Sheet(sheet.clone()));
    assert_eq!(st.drafts.get(DeployField::MemoryMb), "2048");
    assert_eq!(st.drafts.get(DeployField::SurgeHeadroomMb), "256");
    st.drafts.set(DeployField::MemoryMb, "1024");
    st.drafts.set(DeployField::SurgeHeadroomMb, "128");
    assert_eq!(commands(&st, &model, &stage.facts(), &sheet), ["azproxy set memory-mb=1024 surge-headroom-mb=128 --network main"]);
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Memory);
    let (_, job) = job_of(cmds).expect("memory job");
    let cmds = apply(&mut st, &mut model, &stage.facts(), run(job));
    assert_eq!((model.network(&net_id).unwrap().memory_mb, model.network(&net_id).unwrap().surge_headroom_mb), (Some(1024), Some(128)));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Save)));

    // Invalid headroom refuses without starting a job.
    st.drafts.set(DeployField::SurgeHeadroomMb, "1024");
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Memory);
    assert_eq!(said(&cmds), Some("azworkspace-networks-headroom-too-large"));
}

/// Only what is typed is trimmed: `site ` and `site` are two folders.
#[test]
fn a_folder_with_a_space_at_its_end_is_the_one_that_is_deployed() {
    let (mut model, stage, _machines) = world();
    let sheet = DeploySheet::Deploy { page: page(&model, "Documentation") };
    let mut st = DeployUi::default();
    let form = DeployAct::Form { page: page(&model, "Documentation"), folder: "/work/docs ".to_string() };
    update(&mut st, &mut model, &stage.facts(), None, form);
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Deploy);
    let source_of = |cmds: Vec<Cmd>| match job_of(cmds).expect("a job").1.call {
        Call::Deploy { source, .. } => source,
        _ => panic!("another call"),
    };
    assert_eq!(source_of(cmds), DeploySource::Folder("/work/docs ".to_string()));
    st.drafts.path = " /work/docs  ".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), DeployAct::Deploy);
    assert_eq!(source_of(cmds), DeploySource::Folder("/work/docs".to_string()), "this one was typed");
}
