//! What the move of the DNS looks like, page by page: the buttons each page has and the ones it must
//! not have, the card on the names page, the English words that say what a button does, and the
//! German words without the informal "du". The world is the sample world; nothing here reaches a real
//! name server or a real Cloudflare account.

use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::sample, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_e2e_move_dns::scene,
    ws_fakes::CASE_NO_TEMPLATE,
    ws_move_dns::MoveUi,
    Manager,
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

fn window() -> Ws {
    Ws::with(PathBuf::from(NOWHERE), sample(), Limits::default(), Services::sample(), None)
}

/// The open page of the move, in the frame.
fn drawn(ws: &Ws) -> Dom {
    let app = RefAny::new(());
    ws_flow::frame(&app, false, flow_page(ws, &app))
}

/// What the main button does (`None`: it waits).
fn main_of(ws: &Ws) -> Option<MoveAct> {
    match main(ws) {
        Main::Go { press: Press::Act(pressed), .. } => match *pressed {
            Act::Move(pressed) => Some(pressed),
            other => panic!("the main button of the move does {other:?}"),
        },
        Main::Go { press: Press::Apps(_), .. } | Main::Held { .. } => None,
    }
}

/// The page of the scene `name`.
fn page_of(name: &str) -> (Ws, Dom) {
    let mut ws = window();
    scene(&mut ws, name).expect("the scene is made");
    let dom = drawn(&ws);
    (ws, dom)
}

fn has(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(crate::has_id(dom, id), "{id}");
    }
}

fn has_not(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(!crate::has_id(dom, id), "{id}");
    }
}

fn manager(ws: Ws) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws = ws;
    m
}

// ---- the pages ----

#[test]
fn the_first_page_says_what_happens_and_has_the_field_for_the_key() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-intro");
    assert_eq!(main_of(&ws), Some(MoveAct::Start));
    has(&dom, &["workspace-flow-move-dns", "workspace-move-domain", "workspace-move-lead", "workspace-move-does-0", "workspace-move-does-1", "workspace-move-does-2"]);
    has(&dom, &["workspace-move-key", "workspace-flow-main", "workspace-flow-cancel"]);
    has_not(&dom, &["workspace-move-key-kept", "workspace-move-table", "workspace-move-problem", "workspace-flow-back"]);
}

#[test]
fn a_key_that_was_refused_shows_why_on_the_first_page() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-failed");
    assert_eq!(ws.mover.phase, Phase::Intro);
    has(&dom, &["workspace-move-problem", "workspace-move-key"]);
    assert_eq!(main_of(&ws), Some(MoveAct::Start));
}

#[test]
fn the_table_has_the_rows_the_paste_box_and_the_buttons_of_the_first_step() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-review");
    assert_eq!(main_of(&ws), Some(MoveAct::AskCopy));
    has(&dom, &["workspace-move-scan", "workspace-move-counts", "workspace-move-table", "workspace-move-row-0", "workspace-move-row-9"]);
    has(&dom, &["workspace-move-dnssec", "workspace-move-paste", "workspace-move-paste-read", "workspace-move-check"]);
    has_not(&dom, &["workspace-move-row-10", "workspace-flow-back"]);
}

#[test]
fn a_table_longer_than_the_page_shows_a_part_and_says_how_many_more() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    scene(&mut ws, "sheet-move-review").expect("the scene is made");
    if let Some(review) = ws.mover.review.as_mut() {
        let row = review.rows[0].clone();
        review.rows = vec![row; ROWS_SHOWN + 5];
    }
    let dom = drawn(&ws);
    has(&dom, &[&format!("workspace-move-row-{}", ROWS_SHOWN - 1), "workspace-move-rows-more"]);
    has_not(&dom, &[&format!("workspace-move-row-{ROWS_SHOWN}")]);
}

#[test]
fn a_pasted_file_says_how_many_lines_it_held() {
    let _words = crate::l10n::in_english();
    let (_ws, dom) = page_of("sheet-move-paste");
    has(&dom, &["workspace-move-file", "workspace-move-paste"]);
}

#[test]
fn the_page_that_says_what_is_added_has_one_button_that_adds_and_one_that_goes_back() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-confirm-copy");
    assert_eq!(main_of(&ws), Some(MoveAct::Copy));
    has(&dom, &["workspace-move-confirm-0", "workspace-move-confirm-1", "workspace-move-confirm-2", "workspace-move-confirm-3", "workspace-flow-back"]);
    has_not(&dom, &["workspace-move-paste", "workspace-move-table"]);
}

#[test]
fn after_the_lines_are_added_the_way_on_is_open_and_the_button_that_adds_is_gone() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-copied");
    assert!(ws.mover.ready().is_ok());
    has(&dom, &["workspace-move-copied"]);
    assert_eq!(main_of(&ws), Some(MoveAct::ToServers));
}

#[test]
fn dnssec_shows_red_on_the_table_and_says_why_the_way_on_is_shut() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-dnssec");
    assert_eq!(ws.mover.phase, Phase::Review);
    has(&dom, &["workspace-move-dnssec", "workspace-move-problem"]);
    let Main::Held { why, .. } = main(&ws) else { panic!("the way on is shut") };
    assert_eq!(Some(why), ws.mover.ready().err().map(|why| say(&why)));
}

#[test]
fn the_page_of_the_name_servers_has_the_two_servers_with_copy_buttons_and_the_button_that_says_i_changed_them() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-servers");
    assert_eq!(main_of(&ws), Some(MoveAct::Switched));
    has(&dom, &["workspace-move-servers-lead", "workspace-move-new-0", "workspace-move-new-1", "workspace-move-new-copy-0", "workspace-move-new-copy-1", "workspace-move-old-0", "workspace-move-old-1"]);
    has(&dom, &["workspace-move-dnssec", "workspace-flow-back"]);
    has_not(&dom, &["workspace-move-paste"]);
}

#[test]
fn the_wait_has_the_look_and_the_way_back_and_not_the_button_that_says_i_changed_them() {
    let _words = crate::l10n::in_english();
    for name in ["sheet-move-wait-old", "sheet-move-wait-new", "sheet-move-reopened"] {
        let (ws, dom) = page_of(name);
        assert_eq!(main_of(&ws), Some(MoveAct::Look));
        has(&dom, &["workspace-move-wait-note", "workspace-move-new-0", "workspace-move-back"]);
        // the name servers are changed: no button of the window stops that
        has_not(&dom, &["workspace-flow-cancel", "workspace-flow-back"]);
    }
    let (_ws, dom) = page_of("sheet-move-wait-old");
    has(&dom, &["workspace-move-wait"]);
}

#[test]
fn the_check_lists_every_line_and_the_one_that_is_not_right_is_there() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-verify");
    assert_eq!(ws.mover.phase, Phase::Verify);
    has(&dom, &["workspace-move-verify-lead", "workspace-move-checks", "workspace-move-check-0", "workspace-move-check-7", "workspace-move-back"]);
    assert_eq!(main_of(&ws), Some(MoveAct::Verify));
    has_not(&dom, &["workspace-move-done", "workspace-move-check-8"]);
}

#[test]
fn the_end_says_what_stays_and_still_offers_the_way_back() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-done");
    assert_eq!(ws.mover.phase, Phase::Done);
    has(&dom, &["workspace-move-done", "workspace-move-done-0", "workspace-move-done-1", "workspace-move-done-2", "workspace-move-back"]);
    assert_eq!(main_of(&ws), Some(MoveAct::Close));
}

#[test]
fn go_back_has_a_page_that_says_what_it_does_and_a_page_with_the_old_servers() {
    let _words = crate::l10n::in_english();
    let (ws, dom) = page_of("sheet-move-back-confirm");
    assert_eq!(main_of(&ws), Some(MoveAct::Back));
    has(&dom, &["workspace-move-back-0", "workspace-move-back-1", "workspace-move-back-2", "workspace-flow-back"]);
    let (ws, dom) = page_of("sheet-move-back-done");
    assert_eq!(ws.mover.phase, Phase::Back);
    has(&dom, &["workspace-move-gone-lead", "workspace-move-old-0", "workspace-move-old-copy-0", "workspace-move-again"]);
    assert_eq!(main_of(&ws), Some(MoveAct::Close));
}

#[test]
fn the_pages_that_wait_for_work_say_so_and_have_no_button_that_does_something() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    for (phase, id) in [(Phase::Opening, "workspace-move-opening"), (Phase::Starting, "workspace-move-starting"), (Phase::Copying, "workspace-move-copying")] {
        ws.mover = MoveUi { domain: CASE_NO_TEMPLATE.to_string(), phase, ..MoveUi::default() };
        let dom = drawn(&ws);
        has(&dom, &["workspace-flow-move-dns", id]);
        assert_eq!(main_of(&ws), None, "{phase:?}");
    }
}

#[test]
fn the_page_of_the_accounts_has_one_button_for_each_account() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.mover = MoveUi {
        domain: CASE_NO_TEMPLATE.to_string(),
        phase: Phase::Accounts,
        accounts: vec![azworkspace_core::registrar::Account { id: "a".repeat(32), name: "First".to_string() }, azworkspace_core::registrar::Account { id: "b".repeat(32), name: "Second".to_string() }],
        ..MoveUi::default()
    };
    let dom = drawn(&ws);
    has(&dom, &["workspace-move-accounts", "workspace-move-account-0", "workspace-move-account-1"]);
    has_not(&dom, &["workspace-move-account-2"]);
}

#[test]
fn a_run_without_a_key_in_the_key_store_shows_the_field_on_the_wait_and_a_run_with_one_does_not() {
    let _words = crate::l10n::in_english();
    let (mut ws, dom) = page_of("sheet-move-wait-old");
    has_not(&dom, &["workspace-move-key", "workspace-move-key-save"]);
    ws.mover.key_kept = false;
    let dom = drawn(&ws);
    has(&dom, &["workspace-move-key-lost", "workspace-move-key", "workspace-move-key-save"]);
    // a key is there, but Cloudflare refuses it: what it needs, and the field
    ws.mover.key_kept = true;
    ws.mover.token = TokenSaid::Refused;
    for phase in [Phase::Review, Phase::Servers, Phase::Waiting, Phase::Verify] {
        ws.mover.phase = phase;
        let dom = drawn(&ws);
        has(&dom, &["workspace-move-key-where", "workspace-move-key", "workspace-move-key-save"]);
        has_not(&dom, &["workspace-move-key-lost"]);
    }
}

#[test]
fn cancel_asks_only_when_a_pasted_file_would_be_lost() {
    let (mut ws, _dom) = page_of("sheet-move-review");
    let asks = |ws: &Ws| matches!(flow_page(ws, &RefAny::new(())).cancel, Some(Press::Act(pressed)) if matches!(*pressed, Act::Ask(_)));
    assert!(!asks(&ws));
    ws.drafts.move_file = "shop.example. IN A 203.0.113.80".to_string();
    assert!(asks(&ws));
}

// ---- the card ----

#[test]
fn the_names_page_of_a_domain_at_another_company_has_the_card_and_one_at_cloudflare_has_none() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    scene(&mut ws, "names-move").expect("the scene is made");
    let m = manager(ws);
    let dom = crate::ws_domains::page(&m, &RefAny::new(()), &[]);
    has(&dom, &["workspace-page-names", "workspace-move-card", "workspace-move-card-start"]);
    has_not(&dom, &["workspace-move-card-open", "workspace-move-card-state"]);
    let mut ws = window();
    scene(&mut ws, "names-move").expect("the scene is made");
    ws.domain_open = Some(crate::ws_fakes::CASE_CONNECT.to_string());
    let _added = ws.workspace.add_domain(crate::ws_fakes::CASE_CONNECT, &Limits::default());
    ws.domain_view(crate::ws_fakes::CASE_CONNECT);
    let services = ws.services.clone();
    let answer = crate::ws_jobs::run(crate::ws_jobs::WsJob::Discover { domain: crate::ws_fakes::CASE_CONNECT.to_string(), services }, &ws.limits);
    crate::ws_jobs::apply(&mut ws, answer);
    let m = manager(ws);
    let dom = crate::ws_domains::page(&m, &RefAny::new(()), &[]);
    has_not(&dom, &["workspace-move-card"]);
}

#[test]
fn the_names_page_names_the_public_dns_servers_only_when_the_last_look_asked_them() {
    use azworkspace_core::zone_net::CheckSource;
    let after = |source: CheckSource| {
        let mut ws = window();
        scene(&mut ws, "names-move").expect("the scene is made");
        let look = crate::ws_jobs::WsJob::Look { domain: CASE_NO_TEMPLATE.to_string(), records: Vec::new(), source, ptr: None, services: ws.services.clone() };
        let answer = crate::ws_jobs::run(look, &ws.limits);
        crate::ws_jobs::apply(&mut ws, answer);
        crate::ws_domains::page(&manager(ws), &RefAny::new(()), &[])
    };
    has(&after(CheckSource::PublicResolvers), &["workspace-dns-asked"]);
    has_not(&after(CheckSource::ZoneServers), &["workspace-dns-asked"]);
}

#[test]
fn the_card_of_a_move_that_waits_says_where_it_stands_and_opens_the_move() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    scene(&mut ws, "names-move-waiting").expect("the scene is made");
    assert_eq!(ws.sheet, crate::ws::Sheet::None);
    let m = manager(ws);
    let dom = crate::ws_domains::page(&m, &RefAny::new(()), &[]);
    has(&dom, &["workspace-move-card", "workspace-move-card-state", "workspace-move-card-open"]);
    has_not(&dom, &["workspace-move-card-start"]);
}

// ---- the words ----

/// The lines of the section of a language file that starts with `heading`.
fn section_of<'a>(file: &'a str, heading: &str) -> Vec<&'a str> {
    let mut lines = file.lines().skip_while(|line| *line != heading);
    lines.next();
    lines.take_while(|line| !line.starts_with("## ")).filter(|line| !line.trim().is_empty()).collect()
}

const EN_HEADING: &str = "## The move of the DNS to Cloudflare (the card on the names page and the flow)";
const DE_HEADING: &str = "## Der Umzug des DNS zu Cloudflare (die Karte auf der Seite der Namen und der Ablauf)";

/// The words that address a person with "du": whole words, as written. A word that is only a possessive of a
/// third person ("ihre Formeln") is not in the list.
const INFORMAL: [&str; 26] = [
    "du", "Du", "dich", "Dich", "dir", "Dir", "dein", "Dein", "deine", "Deine", "deinen", "Deinen", "deinem", "Deinem",
    "deiner", "Deiner", "deines", "Deines", "euch", "Euch", "euer", "Euer", "eure", "Eure", "euren", "Euren",
];

fn informal_words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| INFORMAL.contains(word)).collect()
}

fn keys_of(file: &str, heading: &str) -> Vec<String> {
    let mut keys: Vec<String> = section_of(file, heading).iter().filter_map(|line| line.split_once(" = ").map(|(key, _)| key.to_string())).collect();
    keys.sort();
    keys
}

#[test]
fn the_german_section_of_the_move_is_without_du() {
    let section = section_of(crate::l10n::DE, DE_HEADING);
    assert!(section.len() > 80, "the section is there: {} lines", section.len());
    let informal: Vec<&str> = section.iter().flat_map(|line| informal_words(line)).collect();
    assert!(informal.is_empty(), "informal words in the section: {informal:?}");
}

#[test]
fn every_german_word_of_the_move_in_both_blocks_is_without_du() {
    let lines: Vec<&str> = crate::l10n::DE.lines().filter(|line| line.starts_with("azworkspace-move-")).collect();
    assert!(lines.len() > 130, "the core crate's words and the sheet's words: {} lines", lines.len());
    let informal: Vec<(&str, Vec<&str>)> = lines.iter().map(|line| (*line, informal_words(line))).filter(|(_, words)| !words.is_empty()).collect();
    assert!(informal.is_empty(), "informal words: {informal:?}");
}

#[test]
fn the_check_for_the_informal_address_finds_du_and_dein_and_leaves_sie_alone() {
    assert_eq!(informal_words("Prüfe deine Verbindung. Du siehst Dein Laufwerk."), vec!["deine", "Du", "Dein"]);
    assert!(informal_words("Prüfen Sie Ihre Verbindung. Die App liest sie.").is_empty());
}

#[test]
fn every_key_of_the_section_is_in_both_languages() {
    let en = keys_of(crate::l10n::EN, EN_HEADING);
    let de = keys_of(crate::l10n::DE, DE_HEADING);
    assert!(en.len() > 80);
    assert_eq!(en, de);
}

#[test]
fn the_english_words_say_what_each_button_does() {
    let _words = crate::l10n::in_english();
    let with = |key: &str| t_args(key, &[("domain", Arg::from("shop.example")), ("count", Arg::from(6_usize))]);
    assert!(with("azworkspace-move-confirm-what").contains("adds 6 DNS records"));
    assert!(with("azworkspace-move-confirm-what").contains("shop.example"));
    assert!(with("azworkspace-move-confirm-go").contains("6 DNS records"));
    assert!(with("azworkspace-move-confirm-no-change").contains("old name servers still answer"));
    assert!(with("azworkspace-move-does-zone").contains("Adds the domain shop.example"));
    assert!(t("azworkspace-move-start").contains("zone"), "the button says that it makes the zone");
    assert!(t("azworkspace-move-switched").contains("changed"));
}

#[test]
fn the_words_of_the_move_have_short_sentences_and_no_slogans() {
    for (file, heading) in [(crate::l10n::EN, EN_HEADING), (crate::l10n::DE, DE_HEADING)] {
        for line in section_of(file, heading) {
            let Some((key, text)) = line.split_once(" = ") else { continue };
            let lower = text.to_lowercase();
            assert!(!lower.contains("one-click") && !lower.contains("one click") && !lower.contains("ein-klick"), "{key}: a slogan");
            assert!(!text.contains('(') || key.starts_with("azworkspace-move-key-where"), "{key}: a parenthesis");
            for sentence in text.split(['.', ':']).map(str::trim).filter(|sentence| !sentence.is_empty()) {
                assert!(sentence.split_whitespace().count() <= 36, "{key}: a sentence of more than 36 words: {sentence}");
            }
        }
    }
}
