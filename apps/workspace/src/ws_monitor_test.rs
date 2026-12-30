use azworkspace_core::{
    admin_model::{sample, KeyOpens, Lock, TakesOrders},
    limits::Limits,
    metrics::{alerts::AlertState, dump, Key, Kind, Limits as MetricLimits, Store},
    server_orders::{Known, Number, ServerId},
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::Effect,
    ws_e2e::made_key,
    ws_fakes::{SampleDoor, SampleTimer},
    ws_monitor_scenes,
};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None)
}

/// What a server says whose timer wrote one value of the processor a minute for `minutes`, the last of them ten minutes ago.
fn with_history(minutes: u64) -> SampleDoor {
    let now = now();
    let base = (now - (minutes + 10) * 60) / 60 * 60;
    let mut history = Store::standard();
    let key = Key::new("server.cpu.pct", &[], &MetricLimits::default()).expect("a key");
    for minute in 0..minutes {
        history.push(&key, Kind::Gauge, base + minute * 60, 10.0 + minute as f64).expect("a point");
    }
    SampleDoor::with_timer(dump::dump(&history, 0, now).text)
}

/// The window of a workspace whose first server takes orders and answers as `door`, looked at for real (what the stand-ins
/// of a scene never do).
fn window_on(door: SampleDoor) -> (Ws, Arc<SampleDoor>) {
    let mut ws = window();
    let door = Arc::new(door);
    ws.workspace.servers[0].key = Some(made_key());
    ws.workspace.servers[0].orders = TakesOrders::Yes { known: Known { server: ServerId([7; 32]), last: Number::new(1), changed: Number::NONE }, lock: Lock::Open, opens: KeyOpens::Shell };
    ws.services.door = door.clone();
    ws.monitor.invented = false;
    (ws, door)
}

/// The job a button asked for, if it asked for one.
fn job_of(out: Vec<Effect>) -> Option<Job> {
    out.into_iter().find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Monitor(job) => Some(*job),
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn a_window_of_invented_history_never_looks_at_anything_by_itself() {
    let mut ws = window();
    assert!(ws.monitor.invented);
    assert!(!due(&ws, now() + 1_000_000));
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Refresh, &mut out);
    assert!(out.is_empty(), "not even a press of Look now");
    assert!(!ws.monitor.busy);
}

#[test]
fn a_look_is_due_when_a_step_has_passed_and_nothing_else_runs_or_asks() {
    let mut ws = window();
    ws.monitor.invented = false;
    ws.services.sample_dns = None;
    let at = now();
    assert!(due(&ws, at), "never looked: due");
    ws.monitor.engine.looked_at = at;
    assert!(!due(&ws, at));
    assert!(!due(&ws, at + step_of(&ws) - 1));
    assert!(due(&ws, at + step_of(&ws)));
    ws.monitor.busy = true;
    assert!(!due(&ws, at + 10_000));
    ws.monitor.busy = false;
    ws.onboarding_open = true;
    assert!(!due(&ws, at + 10_000), "the first setup is on the screen");
}

#[test]
fn the_step_of_the_looks_follows_the_settings_and_has_a_floor() {
    let mut ws = window();
    assert_eq!(step_of(&ws), u64::from(ws.workspace.monitor.settings.look_seconds).max(LOOK_MIN));
    ws.workspace.monitor.settings.look_seconds = 1;
    assert_eq!(step_of(&ws), LOOK_MIN);
    ws.workspace.monitor.settings.look_seconds = 300;
    assert_eq!(step_of(&ws), 300);
}

#[test]
fn the_first_look_reads_the_timer_of_the_server_and_the_next_ones_only_ask_what_is_due() {
    let (mut ws, _) = window_on(with_history(30));
    let server = ws.workspace.servers[0].id.clone();

    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Refresh, &mut out);
    assert!(ws.monitor.busy);
    let job = job_of(out).expect("a look");
    match &job {
        Job::Look { sources, fetches, checks, .. } => {
            assert!(sources.iter().any(|s| s.id().starts_with("server:")), "the server is looked at");
            assert_eq!(fetches.len(), 1, "the timer is read once");
            assert_eq!(fetches[0].server, server);
            assert!(checks.is_empty());
        }
        Job::Install { .. } => panic!("a look was asked for"),
    }
    let next = apply(&mut ws, run(job));
    assert!(!next.save && next.jobs.is_empty(), "the number of the last order alone is not written to the file each minute");
    let orders = ws.workspace.servers[0].orders;
    assert!(matches!(orders, TakesOrders::Yes { known, .. } if known.last > Number::new(1)), "but the window counts on: {orders:?}");
    assert!(!ws.monitor.busy);
    assert!(ws.monitor.fetched.contains(&server));
    assert!(ws.monitor.engine.looked_at > 0);
    let answer = ws.monitor.engine.answer(&Query::of("server.cpu.pct", Range::H1), now());
    assert!(!answer.lines.is_empty(), "the numbers of the timer are in the history");
    assert!(answer.lines[0].points.len() >= 20, "{}", answer.lines[0].points.len());

    // the next look reads nothing again, and asks no timer before ten minutes have passed
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Refresh, &mut out);
    match job_of(out).expect("a look") {
        Job::Look { fetches, checks, .. } => assert!(fetches.is_empty() && checks.is_empty()),
        Job::Install { .. } => panic!("a look was asked for"),
    }
}

#[test]
fn a_server_that_takes_no_orders_is_left_alone_and_the_page_says_why() {
    let (mut ws, _) = window_on(SampleDoor::refusing(Words::new("azworkspace-orders-not-yet").arg("host", "h")));
    let server = ws.workspace.servers[0].id.clone();
    let job = look_job(&ws, now(), true).expect("a look");
    let _next = apply(&mut ws, run(job));
    assert!(ws.monitor.engine.gaps.iter().any(|gap| gap.why.key == "azworkspace-orders-not-yet"), "{:?}", ws.monitor.engine.gaps);
    assert!(ws.monitor.engine.answer(&Query::of("server.reach.down", Range::H1), now()).lines.is_empty(), "nobody calls it dead");
    assert!(!ws.monitor.fetched.contains(&server), "its history is asked for again at the next look");
}

#[test]
fn a_look_is_saved_when_a_server_turned_out_to_be_another_one() {
    let (mut ws, _) = window_on(SampleDoor::default());
    ws.workspace.servers[0].orders = TakesOrders::Yes { known: Known { server: ServerId([8; 32]), last: Number::new(1), changed: Number::NONE }, lock: Lock::Open, opens: KeyOpens::Shell };
    let job = look_job(&ws, now(), true).expect("a look");
    assert!(apply(&mut ws, run(job)).save);
}

#[test]
fn a_shell_that_a_script_left_open_is_closed_after_a_look() {
    let (mut ws, door) = window_on(SampleDoor::default());
    ws.workspace.servers[0].orders = TakesOrders::Yes { known: Known { server: ServerId([7; 32]), last: Number::new(1), changed: Number::NONE }, lock: Lock::Open, opens: KeyOpens::ShellForAScript };
    let job = look_job(&ws, now(), true).expect("a look");
    let mut next = apply(&mut ws, run(job));
    assert_eq!(next.jobs.len(), 1);
    let answer = crate::ws_jobs::run(next.jobs.remove(0), &ws.limits);
    let _next = crate::ws_jobs::apply(&mut ws, answer);
    assert_eq!(crate::ws_orders::opens_noted(&ws, &ws.workspace.servers[0].id), KeyOpens::OnlyOrders);
    assert_eq!(door.ssh_keys().last().map(|(what, ..)| *what), Some("opens only orders"));
}

#[test]
fn only_one_look_runs_at_a_time() {
    let (mut ws, _) = window_on(with_history(5));
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Refresh, &mut out);
    assert_eq!(out.len(), 1);
    reduce(&mut ws, MonitorAct::Refresh, &mut out);
    reduce(&mut ws, MonitorAct::Tick, &mut out);
    assert_eq!(out.len(), 1, "the second press waits for the first look");
}

#[test]
fn a_server_without_a_key_is_not_looked_at_and_gets_no_zero() {
    let mut ws = window();
    ws.monitor.invented = false;
    // the sample server has its code confirmed and no key
    assert!(ws.workspace.servers[0].key.is_none());
    let job = look_job(&ws, now(), true).expect("the other sources are looked at");
    match job {
        Job::Look { sources, fetches, .. } => {
            assert!(fetches.is_empty());
            assert!(!sources.iter().any(|s| s.id().starts_with("server:") || s.id().starts_with("mail:") || s.id().starts_with("drive:")));
        }
        Job::Install { .. } => panic!("a look was asked for"),
    }
}

#[test]
fn the_timer_is_put_on_a_server_that_has_a_key_and_a_server_without_one_says_why_not() {
    let (mut ws, door) = window_on(SampleDoor::default());
    assert_eq!(door.timer(), SampleTimer::Off);
    let server = ws.workspace.servers[0].id.clone();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::InstallTimer(server.clone()), &mut out);
    assert!(ws.monitor.installing.contains(&server));
    let job = job_of(out).expect("an install");
    assert!(matches!(job, Job::Install { .. }));
    // a second press while it is put on does nothing
    let mut again = Vec::new();
    reduce(&mut ws, MonitorAct::InstallTimer(server.clone()), &mut again);
    assert!(again.is_empty());
    let _next = apply(&mut ws, run(job));
    assert!(ws.monitor.installing.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-monitor-installed"));
    assert!(matches!(door.timer(), SampleTimer::On { .. }));
    assert_eq!(ws.monitor.engine.looked_at, 0, "the next look reads what the timer wrote");

    let mut bare = window();
    bare.monitor.invented = false;
    let mut out = Vec::new();
    let id = bare.workspace.servers[0].id.clone();
    reduce(&mut bare, MonitorAct::InstallTimer(id), &mut out);
    assert!(out.is_empty());
    assert_eq!(bare.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-monitor-install-needs-key"));
}

#[test]
fn the_form_of_a_panel_makes_the_panel_or_says_what_is_wrong() {
    let mut editor = Editor::new("mine");
    assert_eq!(editor.build().unwrap_err().key, "azworkspace-monitor-title-empty");
    editor.title = "Disk".to_string();
    editor.warn = "abc".to_string();
    assert_eq!(editor.build().unwrap_err().key, "azworkspace-monitor-threshold-invalid");
    editor.warn = "85,5".to_string();
    editor.fail = "95".to_string();
    let panel = editor.build().expect("a panel");
    assert_eq!(panel.thresholds.len(), 2);
    assert!(panel.thresholds.iter().any(|t| (t.value.get() - 85.5).abs() < 1e-9 && t.level == Level::Warn));
    assert_eq!(panel.title, Title::Text("Disk".to_string()));
}

#[test]
fn a_metric_brings_the_way_it_is_folded_and_drawn() {
    let mut editor = Editor::new("mine");
    let at = |name: &str| CATALOG.iter().position(|i| i.name == name).expect("a metric of the catalog");
    editor.pick_metric(at("server.net.rx.bytes"));
    assert_eq!((editor.agg, editor.kind), (Agg::Rate, PanelKind::Area));
    editor.pick_metric(at("server.reach.down"));
    assert_eq!((editor.agg, editor.kind), (Agg::Max, PanelKind::StateTimeline));
    editor.pick_metric(at("server.cpu.pct"));
    assert_eq!((editor.agg, editor.kind), (Agg::Avg, PanelKind::Line));
    editor.pick_metric(usize::MAX);
    assert_eq!(editor.metric, CATALOG.len() - 1);
}

#[test]
fn a_dashboard_of_the_user_is_made_filled_moved_and_deleted_through_its_buttons() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::NewDashboard, &mut out);
    assert!(out.iter().any(|e| matches!(e, Effect::Save)));
    assert_eq!(ws.workspace.monitor.dashboards.len(), 1);
    let id = ws.monitor.dashboard.clone();
    assert_ne!(id, "overview");

    reduce(&mut ws, MonitorAct::PanelNew, &mut out);
    let editor = ws.monitor.editor.as_mut().expect("the form");
    editor.title = "Queue".to_string();
    reduce(&mut ws, MonitorAct::EditorSave, &mut out);
    assert!(ws.monitor.editor.is_none());
    for title in ["Second", "Third"] {
        reduce(&mut ws, MonitorAct::PanelNew, &mut out);
        ws.monitor.editor.as_mut().expect("the form").title = title.to_string();
        reduce(&mut ws, MonitorAct::EditorSave, &mut out);
    }
    let dashboard = open_dashboard(&ws).expect("the dashboard");
    let ids: Vec<String> = dashboard.rows.iter().flat_map(|r| r.panels.iter().map(|p| p.id.clone())).collect();
    assert_eq!(ids.len(), 3);

    // a copy of a panel, a move, a change, a delete
    reduce(&mut ws, MonitorAct::PanelCopy(ids[0].clone()), &mut out);
    assert_eq!(open_dashboard(&ws).expect("the dashboard").rows.iter().map(|r| r.panels.len()).sum::<usize>(), 4);
    reduce(&mut ws, MonitorAct::PanelMove(ids[2].clone(), Move::Up), &mut out);
    reduce(&mut ws, MonitorAct::PanelPlace(ids[2].clone(), Spot::Before(ids[0].clone())), &mut out);
    let first = open_dashboard(&ws).expect("the dashboard").rows[0].panels[0].id.clone();
    assert_eq!(first, ids[2], "a panel is dragged before another one");
    reduce(&mut ws, MonitorAct::PanelEdit(ids[1].clone()), &mut out);
    let editor = ws.monitor.editor.as_mut().expect("the form with the panel");
    assert_eq!(editor.title, "Second");
    editor.title = "Renamed".to_string();
    reduce(&mut ws, MonitorAct::EditorSave, &mut out);
    let titles: Vec<String> = open_dashboard(&ws).expect("the dashboard").rows.iter().flat_map(|r| r.panels.iter()).map(|p| format!("{:?}", p.title)).collect();
    assert!(titles.iter().any(|t| t.contains("Renamed")), "{titles:?}");
    reduce(&mut ws, MonitorAct::PanelDelete(ids[0].clone()), &mut out);
    assert_eq!(open_dashboard(&ws).expect("the dashboard").rows.iter().map(|r| r.panels.len()).sum::<usize>(), 3);

    reduce(&mut ws, MonitorAct::RenameOpen, &mut out);
    ws.monitor.rename = Some("Mail health".to_string());
    reduce(&mut ws, MonitorAct::RenameSave, &mut out);
    assert!(ws.monitor.rename.is_none());
    reduce(&mut ws, MonitorAct::DeleteDashboard, &mut out);
    assert!(ws.workspace.monitor.dashboards.is_empty());
    assert_eq!(open_id(&ws), "overview");
}

#[test]
fn a_shipped_dashboard_cannot_be_changed_and_says_so() {
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::DeleteDashboard, &mut out);
    assert!(ws.workspace.monitor.dashboards.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-monitor-shipped"));
    assert!(out.is_empty());
}

#[test]
fn whoever_changes_a_built_in_dashboard_gets_one_of_his_own_and_finds_it_again() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let mut out = Vec::new();
    // looking and arranging change nothing
    reduce(&mut ws, MonitorAct::Arrange(Arranging::On), &mut out);
    assert!(ws.workspace.monitor.dashboards.is_empty() && out.is_empty());
    let before = open_dashboard(&ws).expect("the overview");
    let first = before.rows[0].panels[0].id.clone();
    reduce(&mut ws, MonitorAct::PanelEdit(first.clone()), &mut out);
    assert!(ws.workspace.monitor.dashboards.is_empty(), "a form that is only open keeps nothing");
    reduce(&mut ws, MonitorAct::EditorCancel, &mut out);
    reduce(&mut ws, MonitorAct::PanelDelete(first.clone()), &mut out);
    let own = open_dashboard(&ws).expect("the copy");
    assert!(!own.shipped && own.panel(&first).is_none());
    assert_eq!(title_text(&own.title), "Overview (customized)");
    assert!(ws.workspace.monitor.dashboard("overview").expect("it stays").panel(&first).is_some());
    // the next change goes to the same one
    let second = own.rows[0].panels[0].id.clone();
    reduce(&mut ws, MonitorAct::PanelCopy(second), &mut out);
    assert_eq!(ws.workspace.monitor.dashboards.len(), 1);
    // it opens again when nothing was chosen yet
    ws.monitor.dashboard = String::new();
    assert_eq!(open_id(&ws), own.id);
    // another built-in one gets a copy of its own
    ws.monitor.dashboard = "mail".to_string();
    reduce(&mut ws, MonitorAct::PanelNew, &mut out);
    ws.monitor.editor.as_mut().expect("the form").title = "Queue".to_string();
    reduce(&mut ws, MonitorAct::EditorSave, &mut out);
    let mail = open_dashboard(&ws).expect("the copy of the mail dashboard");
    assert_eq!(mail.from.as_deref(), Some("mail"));
    let ids = dashboard_ids(&ws);
    assert!(["overview", "mail"].into_iter().chain([own.id.as_str(), mail.id.as_str()]).all(|id| ids.iter().any(|one| one == id)));
}

#[test]
fn every_panel_of_a_dashboard_goes_into_one_csv_with_one_head() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    crate::ws_monitor_scenes::apply(&mut ws, "monitor-overview");
    reduce(&mut ws, MonitorAct::CsvAll, &mut Vec::new());
    let shown = ws.monitor.export.as_ref().expect("the file");
    assert_eq!(shown.text.lines().filter(|line| line.starts_with("time,series")).count(), 1);
    assert!(shown.text.contains("server.cpu.pct") && shown.text.contains("server.disk"), "more than one panel is in it");
}

#[test]
fn a_form_with_a_problem_stays_open_with_what_was_typed() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::NewDashboard, &mut out);
    reduce(&mut ws, MonitorAct::PanelNew, &mut out);
    reduce(&mut ws, MonitorAct::EditorSave, &mut out);
    let editor = ws.monitor.editor.as_ref().expect("the form stays");
    assert_eq!(editor.problem.as_ref().map(|w| w.key.as_str()), Some("azworkspace-monitor-title-empty"));
    reduce(&mut ws, MonitorAct::EditorCancel, &mut out);
    assert!(ws.monitor.editor.is_none());
}

#[test]
fn a_dashboard_goes_out_as_json_and_comes_back_as_one_of_the_users() {
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::ExportDashboard, &mut out);
    let shown = ws.monitor.export.clone().expect("the export");
    assert_eq!(shown.title, "azworkspace-graphs-export-dashboard");
    assert_eq!(shown.file, "dashboard-overview.json");
    reduce(&mut ws, MonitorAct::ExportClose, &mut out);
    assert!(ws.monitor.export.is_none());

    reduce(&mut ws, MonitorAct::ImportOpen, &mut out);
    ws.monitor.import = Some(shown.text.clone());
    reduce(&mut ws, MonitorAct::ImportApply, &mut out);
    assert!(ws.monitor.import.is_none());
    assert_eq!(ws.workspace.monitor.dashboards.len(), 1);
    assert!(!open_dashboard(&ws).expect("the imported one").shipped);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-graphs-imported"));

    // text that is no dashboard changes nothing and stays in the box
    reduce(&mut ws, MonitorAct::ImportOpen, &mut out);
    ws.monitor.import = Some("{ not a dashboard".to_string());
    reduce(&mut ws, MonitorAct::ImportApply, &mut out);
    assert_eq!(ws.monitor.import.as_deref(), Some("{ not a dashboard"));
    assert_eq!(ws.workspace.monitor.dashboards.len(), 1);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-monitor-import-invalid"));
}

#[test]
fn the_values_of_a_panel_are_offered_as_csv_to_copy_or_to_save() {
    let mut ws = window();
    ws_monitor_scenes::apply(&mut ws, "monitor-overview");
    let panel = open_dashboard(&ws).and_then(|d| d.rows.get(2).and_then(|r| r.panels.first().cloned())).expect("the cpu panel");
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Csv(panel.id.clone()), &mut out);
    let shown = ws.monitor.export.clone().expect("the csv");
    assert_eq!(shown.title, "azworkspace-graphs-export-csv");
    assert_eq!(shown.file, "server.cpu.pct-24h.csv");
    assert!(shown.text.starts_with("time,series,value,unit"));
    assert!(shown.text.lines().count() > 100);
    reduce(&mut ws, MonitorAct::ExportCopy, &mut out);
    assert!(out.iter().any(|e| matches!(e, Effect::CopySays(text, _) if *text == shown.text)));
    reduce(&mut ws, MonitorAct::ExportSave, &mut out);
    assert!(out.iter().any(|e| matches!(e, Effect::SaveAs { name, text } if *name == shown.file && *text == shown.text)));
}

#[test]
fn the_range_and_the_refresh_are_chosen_with_chips_and_the_refresh_is_kept() {
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Range(Range::D7), &mut out);
    assert_eq!(ws.monitor.range, Range::D7);
    assert!(out.is_empty());
    reduce(&mut ws, MonitorAct::AutoRefresh(30), &mut out);
    assert_eq!(ws.workspace.monitor.settings.refresh_seconds, 30);
    assert!(out.iter().any(|e| matches!(e, Effect::Save)));
}

#[test]
fn the_page_is_drawn_again_by_itself_only_on_graphs_and_alerts_and_only_once_a_step() {
    let mut ws = window();
    ws_monitor_scenes::apply(&mut ws, "monitor-overview");
    ws.workspace.monitor.settings.refresh_seconds = 30;
    ws.monitor.redrawn = now() - 31;
    assert!(redraw_due(&ws, now()));
    ws.monitor.redrawn = now();
    assert!(!redraw_due(&ws, now()));
    ws.monitor.redrawn = now() - 31;
    ws.workspace.monitor.settings.refresh_seconds = 0;
    assert!(!redraw_due(&ws, now()), "off");
    ws.workspace.monitor.settings.refresh_seconds = 30;
    ws.open_section(Section::Servers);
    assert!(!redraw_due(&ws, now()), "the Servers tab shows no numbers of the history");
    ws_monitor_scenes::apply(&mut ws, "monitor-alerts");
    ws.workspace.monitor.settings.refresh_seconds = 30;
    ws.monitor.redrawn = now() - 31;
    assert!(redraw_due(&ws, now()));
}

#[test]
fn an_alert_that_fires_is_told_once_and_a_line_of_the_list_that_belongs_to_its_page() {
    let mut ws = window();
    ws_monitor_scenes::apply(&mut ws, "monitor-alerts");
    let server = ws.workspace.servers[0].id.clone();
    let lines = ws.lines();
    let disk = lines.iter().find(|l| l.id.starts_with("alert:disk-85")).expect("the disk line");
    assert_eq!(disk.place, Place::Server(server.clone()));
    assert_eq!(disk.level, Level::Warn);
    assert_eq!(disk.source, ws.workspace.servers[0].name);
    let cert = lines.iter().find(|l| l.id.starts_with("alert:cert-14")).expect("the certificate line");
    assert_eq!(cert.place, Place::Server(server), "the certificate is on the server: its repair runs there");
    assert!(cert.fix.is_some(), "the certificate can be asked for again");

    // a window that starts with no memory of the alerts judges them again and asks once
    ws.monitor.engine.alerts = AlertState::default();
    ws.monitor.to_notify.clear();
    let events = ws.monitor.engine.judge(now());
    tell(&mut ws, &events);
    let keys: Vec<&str> = ws.monitor.to_notify.iter().map(|w| w.key.as_str()).collect();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.contains(&"azworkspace-alert-disk-85") && keys.contains(&"azworkspace-alert-cert-14"));
    let again = ws.monitor.engine.judge(now());
    assert!(again.is_empty(), "{again:?}");

    // the switch in the settings: the lines stay, the system says nothing
    let mut out = Vec::new();
    reduce(&mut ws, MonitorAct::Tell(false), &mut out);
    assert!(out.iter().any(|effect| matches!(effect, Effect::Save)));
    ws.monitor.engine.alerts = AlertState::default();
    ws.monitor.to_notify.clear();
    let events = ws.monitor.engine.judge(now());
    assert!(!events.is_empty());
    tell(&mut ws, &events);
    assert!(ws.monitor.to_notify.is_empty());
}

#[test]
fn an_answer_with_nothing_in_it_ends_the_look_and_changes_nothing_else() {
    let mut ws = window();
    ws.monitor.invented = false;
    ws.monitor.busy = true;
    let at = now();
    let answer = Answer::Looked { collected: Collected::default(), looked: Vec::new(), fetched: Vec::new(), checked: Vec::new(), heard: Vec::new(), at };
    let next = apply(&mut ws, answer);
    assert!(!ws.monitor.busy && !next.save && next.jobs.is_empty());
    assert_eq!(ws.monitor.engine.looked_at, at);
}

/// What an alert says already is not said a second time by the look at the server, whatever the look finds.
#[test]
fn what_an_alert_and_a_look_both_found_is_one_line() {
    let mut ws = window();
    ws_monitor_scenes::apply(&mut ws, "monitor-alerts");
    let server = ws.workspace.servers[0].id.clone();
    let line = |check: &str| Line { id: format!("server:{server}:{check}"), level: Level::Warn, source: String::new(), words: Words::new("azworkspace-alerts-none"), fix: None, place: Place::Server(server.clone()) };
    let ids: Vec<String> = with_alerts(&ws, vec![line("disk"), line("certificate"), line("ptr")]).into_iter().map(|line| line.id).collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert!(ids.iter().any(|id| id.ends_with(":ptr")) && !ids.iter().any(|id| id.ends_with(":disk") || id.ends_with(":certificate")));
}

/// Found on the page: the repair of an alert about any service started the mail server again.
#[test]
fn only_the_service_that_the_app_can_start_again_offers_it() {
    let mut ws = window();
    ws_monitor_scenes::apply(&mut ws, "monitor-alerts");
    let server = ws.workspace.servers[0].id.clone();
    for (unit, offered) in [("stalwart.service", true), ("nginx.service", false)] {
        let mut broken = Collected::default();
        broken.put(&MetricLimits::default(), "server.unit.failed", &[("server", server.as_str()), ("unit", unit)], Kind::State, 2.0);
        let at = now();
        for minute in (0..6).rev() {
            ws.monitor.engine.record_from(broken.clone(), at - minute * 60, &["test".to_string()]);
        }
        let _events = judge(&mut ws, at);
        let found = incidents(&ws).into_iter().find(|incident| incident.first.key.label("unit") == Some(unit)).expect("the alert of the service");
        assert_eq!(line_of(&ws, &found).fix.is_some(), offered, "{unit}");
        let mut fine = Collected::default();
        fine.put(&MetricLimits::default(), "server.unit.failed", &[("server", server.as_str()), ("unit", unit)], Kind::State, 0.0);
        ws.monitor.engine.record_from(fine, at, &["test".to_string()]);
        ws.monitor.engine.alerts = AlertState::default();
    }
}

/// Found with three real servers: a key that the app keeps has no file, so every server whose key was pasted or made here "did not
/// answer", also right after its update.
#[test]
fn a_server_whose_key_the_app_keeps_is_looked_at_with_that_key_or_not_at_all() {
    let mut ws = window();
    let id = ws.workspace.servers[0].id.clone();
    let server = ws.workspace.server_mut(&id).expect("a server");
    server.host_key = Some("SHA256:c2FtcGxl".to_string());
    server.key = Some(azworkspace_core::ssh_keys::KeyRef { label: "web".to_string(), path: String::new(), algorithm: String::new(), public_line: None, fingerprint: None, key_id: Some("ab12".to_string()), generated: true });
    let name = server.key.as_ref().and_then(|key| key.store_name()).expect("a key of the app");
    let target = gather::target_of(ws.workspace.server(&id).expect("the server"), &ws.known_hosts()).expect("a way in");
    assert_eq!(target.key_path, std::path::PathBuf::from(format!("store:{name}")));
    // the keyring is closed: it is left out, and nothing is said of it
    ws.services.gate.close();
    assert!(!ws.services.keys_ready());
    assert!(readable(&ws).server(&id).is_none());
    let _opened = ws.services.gate.open("a press");
    assert!(readable(&ws).server(&id).is_some());
}
