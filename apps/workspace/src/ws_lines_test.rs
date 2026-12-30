use azworkspace_core::{
    admin_model::{sample, Mailbox, StepStatus},
    checks::{Check, Fix, Level},
    dns_records::State,
    stalwart_plan::StepId,
    words::Words,
};

use super::*;

#[test]
fn the_sample_workspace_has_nothing_to_look_at_and_its_mail_works() {
    let ws = sample();
    assert!(lines(&ws, 0).is_empty());
    assert_eq!(mail_state(&ws), MailState::Works);
    assert!(setup_steps(&ws).iter().all(|s| s.state == StepState::Done));
}

#[test]
fn an_empty_workspace_has_no_mail_server() {
    let ws = Workspace::default();
    assert_eq!(mail_state(&ws), MailState::NotSet);
    assert!(lines(&ws, 0).is_empty());
    let steps = setup_steps(&ws);
    assert_eq!(steps[0].state, StepState::Next);
    assert!(steps[1..].iter().all(|s| s.state == StepState::Later));
}

#[test]
fn a_failed_check_of_a_server_is_a_line_with_its_fix_and_the_worst_comes_first() {
    let mut ws = sample();
    ws.servers[0].checks = vec![
        Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-expiring")),
        Check::new("service", Level::Fail, Words::new("azworkspace-check-service-stopped").arg("state", "failed")).fixed_by(Fix::RestartService),
        Check::new("ready", Level::Ok, Words::new("azworkspace-check-ready")),
    ];
    let found = lines(&ws, 0);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].level, Level::Fail);
    assert_eq!(found[0].fix, Some(Fix::RestartService));
    assert_eq!(found[0].source, "Mail server");
    assert_eq!(found[1].level, Level::Warn);
    assert_eq!(overall(&found), Level::Fail);
    assert_eq!(to_look_at(&found), 2);
    assert_eq!(mail_state(&ws), MailState::Trouble);
}

#[test]
fn missing_name_lines_are_counted_once_per_domain() {
    let mut ws = sample();
    let records = &mut ws.domains[0].records;
    records[0].state = State::Missing;
    records[1].state = State::Wrong("other".to_string());
    assert!(lines(&ws, 0).iter().any(|l| l.id.ends_with(":move") && l.level == Level::Warn), "mail that was never here is no fault");
    ws.domains[0].mail_move = azworkspace_core::dns_records::MailMove::Now;
    let found = lines(&ws, 0);
    let line = found.iter().find(|l| l.id.ends_with(":required")).expect("a line for the required records");
    assert_eq!(line.level, Level::Fail);
    assert_eq!(line.words.get("count"), Some("2"));
    assert_eq!(line.fix, Some(Fix::AddDnsRecords));
    assert_eq!(mail_state(&ws), MailState::SettingUp);
}

#[test]
fn name_lines_not_asked_yet_only_warn() {
    let mut ws = sample();
    for record in &mut ws.domains[0].records {
        record.state = State::Waiting;
    }
    let found = lines(&ws, 0);
    assert!(found.iter().all(|l| l.level == Level::Warn));
    assert!(found.iter().any(|l| l.id.ends_with(":waiting")));
}

#[test]
fn an_install_that_stopped_is_a_red_line_with_its_reason() {
    let mut ws = sample();
    let words = Words::new("azworkspace-install-checksum").arg("file", "stalwart.tar.gz");
    ws.servers[0].install.set(StepId::Download, StepStatus::Failed(words.clone()));
    let found = lines(&ws, 0);
    assert_eq!(found[0].level, Level::Fail);
    assert_eq!(found[0].words, words);
    assert_eq!(setup_steps(&ws)[0].state, StepState::Failed);
    assert_eq!(mail_state(&ws), MailState::SettingUp);
}

#[test]
fn a_mailbox_that_failed_and_updates_waiting_are_lines_of_their_own() {
    let mut ws = sample();
    let set = |ws: &mut Workspace, mailbox: Mailbox| ws.people[1].mail.as_mut().expect("the sample has addresses").mailbox = mailbox;
    set(&mut ws, Mailbox::No);
    assert!(lines(&ws, 0).is_empty(), "not made yet is an open point and no fault");
    set(&mut ws, Mailbox::Failed(Words::new("azworkspace-check-no-answer")));
    let found = lines(&ws, 3);
    assert_eq!(found.len(), 2);
    assert!(found.iter().any(|l| l.place == Place::Mail));
    // whoever has no mail here lacks no mailbox
    ws.people[1].mail = None;
    assert_eq!(lines(&ws, 3).len(), 1);
    let updates = found.iter().find(|l| l.place == Place::Updates).expect("the updates line");
    assert_eq!(updates.words.get("count"), Some("3"));
}

#[test]
fn the_levels_of_the_sections_follow_where_the_lines_belong() {
    let mut ws = sample();
    ws.domains[0].records[0].state = State::Missing;
    let found = lines(&ws, 1);
    let levels = section_levels(&found);
    // Overview, Domains, Mail, Pages, People, Databases, Servers, Runners, Updates, Settings
    // an update that is ready is no fault: its section has no mark
    assert_eq!(levels, [Level::Ok, Level::Fail, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok]);
}

#[test]
fn the_tiles_name_the_sections_and_count_what_they_hold() {
    let ws = sample();
    let found = lines(&ws, 0);
    let tiles = tiles(&ws, &found, Some(0), Some(0));
    assert_eq!(tiles.len(), 6);
    let sections: Vec<Section> = tiles.iter().map(|tile| tile.section).collect();
    assert_eq!(sections, [Section::Domains, Section::Mail, Section::Pages, Section::People, Section::Servers, Section::Updates]);
    assert_eq!((tiles[2].words, tiles[3].words), ("azworkspace-tile-pages", "azworkspace-tile-people"));
    assert_eq!(tiles[4].count, 1);
    assert_eq!(tiles[1].words, "azworkspace-tile-mail-works");
    assert_eq!(tiles[5].words, "azworkspace-tile-updates-none");
    // "Up to date" is only said when somebody looked, and a server counts as well as an app
    let updates = |ready: Option<usize>, servers: Option<usize>| {
        let tile = super::tiles(&ws, &found, ready, servers).swap_remove(5);
        (tile.words, tile.count)
    };
    assert_eq!(updates(Some(0), None), ("azworkspace-fleet-not-looked", 0));
    assert_eq!(updates(Some(1), Some(2)), ("azworkspace-tile-updates", 3));
    assert_eq!(updates(Some(1), None), ("azworkspace-tile-updates", 1));
    assert_eq!(updates(None, Some(0)), ("azworkspace-fleet-not-looked", 0));
    assert_eq!(updates(None, Some(2)), ("azworkspace-tile-updates", 2));
    assert!(!tiles[4].empty() && !tiles[5].empty() && tiles[2].empty(), "no page yet is no page that is fine");
}

/// Finding 28 of the usability review: a workspace with nothing in it has no green light.
#[test]
fn an_empty_workspace_has_no_tile_that_says_fine_but_the_updates() {
    let ws = Workspace::default();
    let tiles = tiles(&ws, &lines(&ws, 0), Some(0), Some(0));
    assert!(tiles.iter().all(|tile| tile.empty() || tile.section == Section::Updates), "{:?}", tiles.iter().map(|tile| (tile.words, tile.level)).collect::<Vec<_>>());
}

#[test]
fn a_fix_the_server_company_makes_has_no_button() {
    assert_eq!(fix_label(Fix::AtTheHost), None);
    assert!(fix_label(Fix::RestartService).is_some());
    assert!(fix_label(Fix::AddDnsRecords).is_some());
}

#[test]
fn the_status_of_the_mail_is_explained_by_the_worst_line_about_the_mail_and_never_by_an_update() {
    assert!(worst_for_mail(&[]).is_none());
    let mut ws = sample();
    ws.servers[0].checks = vec![
        Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-expiring")),
        Check::new("service", Level::Fail, Words::new("azworkspace-check-service-stopped").arg("state", "failed")).fixed_by(Fix::RestartService),
    ];
    let found = lines(&ws, 4);
    assert!(found.iter().any(|l| l.place == Place::Updates), "the updates are a line");
    let worst = worst_for_mail(&found).expect("a line");
    assert_eq!(worst.level, Level::Fail);
    assert_eq!(worst.fix, Some(Fix::RestartService));
    // when only an update waits there is nothing to explain
    let only_updates = lines(&sample(), 4);
    assert!(!only_updates.is_empty());
    assert!(worst_for_mail(&only_updates).is_none());
}

/// What was never there is no fault: a line is for something that worked or that failed.
#[test]
fn what_is_not_done_yet_is_no_line() {
    let mut ws = sample();
    assert_eq!(oldest_look(&ws), Some(1_800_000_000));
    ws.domains[0].checked_at = 1_700_000_000;
    assert_eq!(oldest_look(&ws), Some(1_700_000_000), "the oldest one");
    ws.servers[0].checked_at = 0;
    ws.servers[0].install = azworkspace_core::admin_model::Install::default();
    assert!(lines(&ws, 0).is_empty());
    // the records of a domain at which nobody has a mailbox yet are to be added; once somebody has one they are missing
    ws.domains[0].records[0].state = State::Missing;
    assert_eq!(lines(&ws, 0).len(), 1);
    for person in &mut ws.people {
        person.mail = None;
    }
    assert!(lines(&ws, 0).is_empty());
    ws.domains[0].mail_server = None;
    assert!(lines(&ws, 0).is_empty(), "a domain without a mail server is no fault");
}
