use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{ws::Services, ws_mail_fakes::SAMPLE_TICKET};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

fn shown_of(name: &str) -> (Ws, serde_json::Value) {
    let mut ws = window();
    crate::ws_e2e::scene(&mut ws, name).expect("a scene");
    let state = state(&ws);
    (ws, state)
}

#[test]
fn every_scene_of_the_mail_tabs_is_in_the_list_of_all_scenes_and_shows_its_tab() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let (ws, state) = shown_of(name);
        assert_eq!(ws.section, Section::Mail, "{name}");
        assert_eq!(state["section"], "mail", "{name}");
        assert_eq!(state["view"], if name.starts_with("mail-reputation") { "reputation" } else { "sending" }, "{name}");
        assert!(ws.notice.is_none(), "{name}: a scene starts without a notice");
        assert_eq!(ws.running, 0, "{name}");
    }
    assert!(!is_scene("groups"));
    assert!(scene(&mut window(), "groups").is_err());
}

#[test]
fn the_scenes_of_the_page_show_the_verdict_their_names_say() {
    for (name, shown) in [
        ("mail-sending", "not-looked"),
        ("mail-sending-open", "open"),
        ("mail-sending-shut", "shut"),
        ("mail-sending-unclear", "unclear"),
        ("mail-sending-failed", "failed"),
        ("mail-sending-linode", "shut"),
        ("mail-sending-hetzner", "shut"),
        ("mail-sending-filed", "shut"),
    ] {
        let (_, state) = shown_of(name);
        assert_eq!(state["mail"]["port25"]["shown"], shown, "{name}");
    }
}

#[test]
fn the_provider_scenes_pick_their_provider_and_the_filed_scene_has_the_ticket_filed() {
    let (_, linode) = shown_of("mail-sending-linode");
    assert_eq!(linode["mail"]["port25"]["provider"], "linode");
    assert_eq!(linode["mail"]["port25"]["filed"], false);
    let (_, hetzner) = shown_of("mail-sending-hetzner");
    assert_eq!(hetzner["mail"]["port25"]["provider"], "hetzner");
    let (_, filed) = shown_of("mail-sending-filed");
    assert_eq!(filed["mail"]["port25"]["provider"], "linode");
    assert_eq!(filed["mail"]["port25"]["filed"], true);
    let (_, plain) = shown_of("mail-sending-shut");
    assert!(plain["mail"]["port25"]["provider"].is_null());
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names_at_the_step_the_picture_needs() {
    for (name, key, step, provider) in [
        ("sheet-ticket-key", "missing", "ready", "linode"),
        ("sheet-ticket-key-ovh", "missing", "ready", "ovhcloud"),
        ("sheet-ticket-preview", "ticket", "ready", "linode"),
        ("sheet-ticket-sent", "ticket", "sent", "linode"),
        ("sheet-ticket-failed", "ticket", "failed", "linode"),
    ] {
        let (ws, state) = shown_of(name);
        assert_eq!(state["sheet"], "port25-ticket", "{name}");
        assert!(matches!(ws.sheet, crate::ws::Sheet::Mail(crate::ws_mail_work::MailSheet::Ticket)), "{name}");
        assert_eq!(state["mail"]["port25"]["key"], key, "{name}");
        assert_eq!(state["mail"]["port25"]["step"], step, "{name}");
        assert_eq!(state["mail"]["port25"]["provider"], provider, "{name}");
    }
}

#[test]
fn the_sent_scene_has_the_number_of_the_ticket_and_the_failed_scene_has_none_and_files_nothing() {
    let (_, sent) = shown_of("sheet-ticket-sent");
    assert_eq!(sent["mail"]["port25"]["sent"], SAMPLE_TICKET);
    assert_eq!(sent["mail"]["port25"]["filed"], true);
    let (_, failed) = shown_of("sheet-ticket-failed");
    assert!(failed["mail"]["port25"]["sent"].is_null());
    assert_eq!(failed["mail"]["port25"]["filed"], false);
}

#[test]
fn a_scene_never_writes_to_the_folder_of_the_user_and_keeps_its_made_up_key_in_memory() {
    for &name in SCENES {
        let (ws, _) = shown_of(name);
        assert!(ws.dir.to_string_lossy().contains("workspace-scene"), "{name}");
        assert!(ws.services.sample_dns.is_some(), "{name}: a sample run");
    }
    let (ws, _) = shown_of("sheet-ticket-preview");
    assert!(ws.services.keyring.get("azworkspace/ticket-key/linode").expect("reads").is_some(), "the made-up key is in the key store of the sample run");
}

#[test]
fn a_scene_starts_over_so_one_after_another_shows_the_same_as_one_alone() {
    let mut ws = window();
    for name in ["sheet-ticket-sent", "mail-sending-filed", "mail-sending"] {
        crate::ws_e2e::scene(&mut ws, name).expect("a scene");
    }
    let (_, alone) = shown_of("mail-sending");
    assert_eq!(state(&ws)["mail"], alone["mail"]);
    assert!(matches!(ws.sheet, crate::ws::Sheet::None));
}

#[test]
fn the_scenes_of_the_relay_show_the_state_their_names_say() {
    let (ws, on) = shown_of("mail-relay-on");
    assert!(ws.mail_ui.relay.settings.for_domain("example.org").is_some());
    assert_eq!(on["mail"]["relay"]["relays"][0]["preset"], "mailgun");
    assert_eq!(on["mail"]["relay"]["looks"][0]["verdict"], "ready");
    assert!(on["sheet"] == "none");
    let (_, direct) = shown_of("mail-relay");
    assert!(direct["mail"]["relay"]["relays"].as_array().is_some_and(Vec::is_empty));
    for (name, choice, said) in [
        ("sheet-relay", "unchosen", "nothing"),
        ("sheet-relay-mailgun", "mailgun", "nothing"),
        ("sheet-relay-own", "own", "nothing"),
        ("sheet-relay-ready", "mailgun", "ready"),
        ("sheet-relay-blocked", "own", "port-blocked"),
        ("sheet-relay-wrong", "mailgun", "wrong-password"),
        ("sheet-relay-failed", "mailgun", "failed"),
    ] {
        let (ws, state) = shown_of(name);
        assert_eq!(state["sheet"], "mail-relay", "{name}");
        assert!(matches!(ws.sheet, crate::ws::Sheet::Mail(crate::ws_mail_work::MailSheet::Relay)), "{name}");
        assert_eq!(state["mail"]["relay"]["form"]["choice"], choice, "{name}");
        assert_eq!(state["mail"]["relay"]["form"]["said"], said, "{name}");
        assert!(ws.mail_ui.relay.settings.entries.is_empty(), "{name}: a test changes nothing");
    }
}

#[test]
fn no_scene_of_the_relay_shows_a_key_in_its_state() {
    for name in SCENES.iter().filter(|n| n.contains("relay")) {
        let mut ws = window();
        crate::ws_e2e::scene(&mut ws, name).expect("a scene");
        assert!(!crate::ws_e2e::state_json(&ws).contains(SAMPLE_RELAY_KEY), "{name}");
    }
}

#[test]
fn the_scenes_of_the_reputation_tab_show_the_findings_their_names_say() {
    for (name, looked, fails, warns) in [
        ("mail-reputation", false, 0, 0),
        ("mail-reputation-good", true, 0, 0),
        ("mail-reputation-listed", true, 3, 0),
        ("mail-reputation-no-rdns", true, 1, 0),
        ("mail-reputation-unsure", true, 0, 3),
        ("mail-reputation-relay", true, 0, 0),
        ("mail-reputation-down", true, 0, 0),
    ] {
        let (_, state) = shown_of(name);
        let rep = &state["mail"]["reputation"];
        assert_eq!(rep["looked"], looked, "{name}");
        assert_eq!(rep["fails"], fails, "{name}: {rep}");
        assert_eq!(rep["warns"], warns, "{name}: {rep}");
    }
    let (_, unsure) = shown_of("mail-reputation-unsure");
    let findings = unsure["mail"]["reputation"]["domains"][0]["findings"].as_array().expect("the findings");
    let warned: Vec<&str> = findings.iter().filter(|one| one["level"] == "warn").filter_map(|one| one["id"].as_str()).collect();
    assert_eq!(warned, ["rep-rdns", "rep-dnsbl-spamcop", "rep-reports"]);
    let (ws, down) = shown_of("mail-reputation-down");
    assert!(ws.mail_ui.rep.looks.iter().all(|(_, l)| l.server.is_some()));
    assert_eq!(down["mail"]["reputation"]["domains"][0]["ip"], crate::ws_mail_fakes::IP_DOWN);
    let (relayed, _) = shown_of("mail-reputation-relay");
    assert!(relayed.mail_ui.relay.settings.for_domain("example.org").is_some());
}
