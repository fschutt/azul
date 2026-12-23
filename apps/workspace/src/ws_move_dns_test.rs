//! The move of a domain's DNS to Cloudflare: what the pages ask for before the zone is made, what is
//! sent only after its own page, what stays off while DNSSEC is on or lines are not copied, the
//! wait, the check of every line, the way back, and what is saved. The world is the sample world of
//! `ws_move_fakes`; nothing here reaches a real name server, registrar or Cloudflare account.

use std::path::PathBuf;

use azworkspace_core::{
    admin_model::sample,
    dns_records::State,
    limits::Limits,
    move_dns::{RowState, Step as CoreStep},
    words::Words,
};
use azworkspace_testbeds::cloudflare_account::Rights;

use super::*;
use crate::{
    ws_actions::reduce,
    ws_e2e::press,
    ws_jobs,
    ws_fakes::{CASE_CONNECT, CASE_NO_TEMPLATE, SAMPLE_CF_TOKEN},
    ws_move_fakes::{MoveWorld, OLD_SERVERS},
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";
const SHOP: &str = CASE_NO_TEMPLATE;
const WRONG_KEY: &str = "not-the-key-0000000000000000000000000";

/// The sample workspace with the shop among its domains; its names are looked up.
fn window() -> (Ws, MoveWorld) {
    let mut ws = Ws::with(PathBuf::from(NOWHERE), sample(), Limits::default(), Services::sample(), None);
    let limits = ws.limits.clone();
    let _added = ws.workspace.add_domain(SHOP, &limits);
    let world = ws.services.mover.world.clone().expect("a sample run has the sample world");
    (ws, world)
}

fn open(ws: &mut Ws) {
    press(ws, act(MoveAct::Open(SHOP.to_string())));
}

fn key_in(ws: &mut Ws, text: &str) {
    ws.drafts.move_key.0 = text.to_string();
}

/// The key typed, "Start" pressed: the zone is made and the old lines are read.
fn started() -> (Ws, MoveWorld) {
    let (mut ws, world) = window();
    open(&mut ws);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    (ws, world)
}

/// The lines are added.
fn copied() -> (Ws, MoveWorld) {
    let (mut ws, world) = started();
    press(&mut ws, act(MoveAct::AskCopy));
    press(&mut ws, act(MoveAct::Copy));
    (ws, world)
}

/// The page of the name servers.
fn at_servers() -> (Ws, MoveWorld) {
    let (mut ws, world) = copied();
    press(&mut ws, act(MoveAct::ToServers));
    (ws, world)
}

/// "I changed them" pressed while the registry still shows the old name servers.
fn waiting() -> (Ws, MoveWorld) {
    let (mut ws, world) = at_servers();
    press(&mut ws, act(MoveAct::Switched));
    (ws, world)
}

/// The names of the jobs a press would start, without running them.
fn jobs_of(ws: &mut Ws, what: MoveAct) -> Vec<String> {
    reduce(ws, act(what)).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(job.name().to_string()) } else { None }).collect()
}

fn problem(ws: &Ws) -> Option<&str> {
    ws.mover.problem.as_ref().map(|why| why.key.as_str())
}

fn saved_step(ws: &Ws) -> Option<CoreStep> {
    ws.services.mover.sessions.load(&ws.dir, SHOP).expect("readable").map(|session| session.step)
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|host| (*host).to_string()).collect()
}

// ---- before the zone is made ----

#[test]
fn the_sheet_opens_on_what_happens_and_nothing_is_made_before_start() {
    let (mut ws, world) = window();
    open(&mut ws);
    assert_eq!(ws.sheet, Sheet::Move(MoveSheet::Run));
    assert_eq!(ws.mover.phase, Phase::Intro);
    assert!(!ws.mover.key_kept);
    assert_eq!(world.account().desk.creates(), 0, "no zone is made by opening");
    assert!(saved_step(&ws).is_none());
}

#[test]
fn start_without_a_key_says_so_and_starts_nothing() {
    let (mut ws, world) = window();
    open(&mut ws);
    assert!(jobs_of(&mut ws, MoveAct::Start).is_empty());
    assert_eq!(problem(&ws), Some("azworkspace-move-key-needed"));
    assert_eq!(ws.mover.phase, Phase::Intro);
    assert_eq!(world.account().desk.creates(), 0);
}

#[test]
fn a_text_that_cannot_be_a_key_is_refused_before_anything_is_sent() {
    let (mut ws, world) = window();
    open(&mut ws);
    key_in(&mut ws, "two words");
    assert!(jobs_of(&mut ws, MoveAct::Start).is_empty());
    assert_eq!(problem(&ws), Some("azworkspace-cf-token-shape"));
    assert_eq!(world.account().desk.creates(), 0);
}

#[test]
fn a_refused_token_is_told_what_the_move_needs() {
    let told = move_words(Words::new("azworkspace-cf-token-denied").arg("code", 403));
    assert_eq!((told.key.as_str(), told.get("code")), ("azworkspace-move-token-denied", Some("403")));
    assert_eq!(move_words(Words::new("azworkspace-cf-token-shape")).key, "azworkspace-cf-token-shape", "any other reason stays");
}

#[test]
fn a_token_that_may_not_add_a_domain_can_be_replaced_also_after_the_sheet_was_closed() {
    const READS_ONLY: &str = "reads-only-000000000000000000000000000";
    let (mut ws, world) = window();
    world.account().add_token(READS_ONLY, Rights { dns_read: true, dns_edit: false, registrar: false });
    open(&mut ws);
    key_in(&mut ws, READS_ONLY);
    press(&mut ws, act(MoveAct::Start));
    assert_eq!((ws.mover.phase, problem(&ws)), (Phase::Intro, Some("azworkspace-move-token-denied")));
    assert_eq!(ws.mover.token, TokenSaid::Refused, "the page has the field again");
    // the sheet is read anew: the token is in the key store, and is refused again
    ws.mover = MoveUi::default();
    open(&mut ws);
    press(&mut ws, act(MoveAct::Start));
    assert_eq!(ws.mover.token, TokenSaid::Refused);
    // a text that cannot be a token is another reason, and the field stays
    key_in(&mut ws, "two words");
    press(&mut ws, act(MoveAct::Start));
    assert_eq!((problem(&ws), ws.mover.token), (Some("azworkspace-cf-token-shape"), TokenSaid::Refused));
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    assert_eq!((ws.mover.phase, problem(&ws), ws.mover.token), (Phase::Review, None, TokenSaid::NothingAgainst));
    assert_eq!(ws.services.keyring.get(KEY_ENTRY).expect("readable").as_deref(), Some(SAMPLE_CF_TOKEN));
}

#[test]
fn a_token_that_left_the_key_store_or_opens_another_account_brings_the_field_back() {
    let (mut ws, _world) = window();
    ws.services.keyring.set(KEY_ENTRY, SAMPLE_CF_TOKEN).expect("kept");
    open(&mut ws);
    assert!(ws.mover.key_kept);
    ws.services.keyring.delete(KEY_ENTRY).expect("deleted");
    press(&mut ws, act(MoveAct::Start));
    assert_eq!((problem(&ws), ws.mover.token), (Some("azworkspace-move-key-needed"), TokenSaid::Refused));
    for key in ["azworkspace-move-no-account", "azworkspace-move-zone-elsewhere"] {
        ws.mover.token = TokenSaid::NothingAgainst;
        apply(&mut ws, Answer::Failed { domain: SHOP.to_string(), why: Words::new(key), phase: Some(Phase::Intro) });
        assert_eq!(ws.mover.token, TokenSaid::Refused, "{key}");
    }
    ws.mover.token = TokenSaid::NothingAgainst;
    apply(&mut ws, Answer::Failed { domain: SHOP.to_string(), why: Words::new("azworkspace-cf-unreachable"), phase: Some(Phase::Intro) });
    assert_eq!(ws.mover.token, TokenSaid::NothingAgainst, "no answer says nothing about the token");
}

#[test]
fn a_look_that_did_not_ask_cloudflare_does_not_take_a_refusal_back() {
    let (mut ws, _world) = waiting();
    let session = Box::new(ws.mover.session.clone().expect("a move is on"));
    let look = |wait: Wait| Answer::Looked { session: session.clone(), wait, saved: Ok(()) };
    let refused = move_words(Words::new("azworkspace-cf-token-denied").arg("code", 403));
    apply(&mut ws, look(Wait::Trouble(refused)));
    assert_eq!(ws.mover.token, TokenSaid::Refused);
    apply(&mut ws, look(Wait::New { asked: false }));
    assert_eq!(ws.mover.token, TokenSaid::Refused);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::SaveKey));
    assert_eq!(ws.mover.token, TokenSaid::NothingAgainst);
}

#[test]
fn a_wrong_key_makes_no_zone_and_is_kept_nowhere() {
    let (mut ws, world) = window();
    open(&mut ws);
    key_in(&mut ws, WRONG_KEY);
    press(&mut ws, act(MoveAct::Start));
    assert_eq!(ws.mover.phase, Phase::Intro, "the first page again, with the reason");
    assert!(ws.mover.problem.is_some());
    assert_eq!(world.account().desk.creates(), 0);
    assert!(ws.drafts.move_key.0.is_empty(), "the key left the field");
    assert_eq!(ws.services.keyring.get(KEY_ENTRY).expect("readable"), None);
    assert!(saved_step(&ws).is_none());
}

#[test]
fn a_key_that_works_is_kept_in_the_key_store_only_and_a_zone_is_made_once() {
    let (ws, world) = started();
    assert_eq!(ws.mover.phase, Phase::Review);
    assert_eq!(world.account().desk.creates(), 1);
    assert!(ws.drafts.move_key.0.is_empty(), "the key left the field");
    assert_eq!(ws.services.keyring.get(KEY_ENTRY).expect("readable").as_deref(), Some(SAMPLE_CF_TOKEN));
    assert!(ws.mover.key_kept);
    assert_eq!(saved_step(&ws), Some(CoreStep::Copy), "the state is saved before the user does anything else");
    assert_eq!(ws.mover.known.get(SHOP), Some(&CoreStep::Copy));
    let shown = format!("{:?} {:?}", ws.drafts, ws.mover);
    assert!(!shown.contains(SAMPLE_CF_TOKEN), "no debug text of the window holds the key");
}

#[test]
fn a_key_that_is_typed_prints_as_stars_and_never_as_its_text() {
    let mut draft = KeyDraft(SAMPLE_CF_TOKEN.to_string());
    assert_eq!(format!("{draft:?}"), "KeyDraft(***)");
    draft.0.clear();
    assert_eq!(format!("{draft:?}"), "KeyDraft(empty)");
    let (mut ws, _world) = window();
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    assert!(!format!("{:?}", ws.drafts).contains(SAMPLE_CF_TOKEN));
}

#[test]
fn a_second_press_of_start_while_the_work_runs_starts_no_second_zone() {
    let (mut ws, world) = window();
    open(&mut ws);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    assert_eq!(jobs_of(&mut ws, MoveAct::Start), vec!["move".to_string()]);
    assert_eq!(ws.mover.phase, Phase::Starting);
    assert!(jobs_of(&mut ws, MoveAct::Start).is_empty());
    assert_eq!(world.account().desk.creates(), 0, "nothing ran yet");
}

#[test]
fn an_unreadable_saved_state_says_so_and_the_first_page_comes() {
    let (mut ws, _world) = window();
    ws.mover = MoveUi { domain: SHOP.to_string(), phase: Phase::Opening, ..MoveUi::default() };
    let _next = apply(&mut ws, Answer::Opened { domain: SHOP.to_string(), key: Ok(false), session: Err(Words::new("azworkspace-move-session-unreadable")) });
    assert_eq!(ws.mover.phase, Phase::Intro);
    assert_eq!(problem(&ws), Some("azworkspace-move-session-unreadable"));
}

#[test]
fn an_answer_for_another_domain_or_another_page_changes_nothing() {
    let (mut ws, _world) = window();
    ws.mover = MoveUi { domain: "other.example".to_string(), phase: Phase::Starting, ..MoveUi::default() };
    let _next = apply(&mut ws, Answer::Accounts { domain: SHOP.to_string(), list: Vec::new() });
    assert_eq!(ws.mover.phase, Phase::Starting);
    let _next = apply(&mut ws, Answer::Failed { domain: SHOP.to_string(), why: Words::new("azworkspace-move-key-needed"), phase: Some(Phase::Intro) });
    assert_eq!(ws.mover.phase, Phase::Starting);
    assert!(ws.mover.problem.is_none());
}

#[test]
fn a_key_that_sees_more_than_one_account_asks_which_before_a_zone_is_made() {
    let (mut ws, world) = window();
    ws.mover = MoveUi { domain: SHOP.to_string(), phase: Phase::Starting, ..MoveUi::default() };
    let list = vec![Account { id: "a".repeat(32), name: "First".to_string() }, Account { id: "b".repeat(32), name: "Second".to_string() }];
    let _next = apply(&mut ws, Answer::Accounts { domain: SHOP.to_string(), list });
    assert_eq!(ws.mover.phase, Phase::Accounts);
    assert!(ws.mover.key_kept, "the key was checked and kept before the list");
    let effects = reduce(&mut ws, act(MoveAct::Pick(1)));
    let account = effects.into_iter().find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Move(job) => match *job {
                Job::Start { account, .. } => account,
                _ => None,
            },
            _ => None,
        },
        _ => None,
    });
    assert_eq!(account, Some("b".repeat(32)), "the second account is the one that is asked for");
    assert_eq!(world.account().desk.creates(), 0);
}

// ---- the table ----

#[test]
fn the_table_holds_every_old_line_against_what_cloudflare_holds() {
    let (ws, _world) = started();
    let review = ws.mover.review.as_ref().expect("the table was read");
    assert_eq!(review.rows.len(), 10, "{:?}", review.rows.iter().map(|row| (&row.name, &row.kind, row.state)).collect::<Vec<_>>());
    assert_eq!(review.count(RowState::Copied), 1, "the web address was found by Cloudflare's own scan");
    assert_eq!(review.count(RowState::Different), 1, "the mail address has another value at Cloudflare");
    assert_eq!(review.count(RowState::CannotCopy), 1, "the service line cannot be read");
    assert_eq!(review.count(RowState::OnlyCloudflare), 1, "the other value of the mail address is a line of its own: it is only at Cloudflare");
    assert_eq!(review.count(RowState::ToCopy), 6);
    assert_eq!(ws.mover.to_copy(), 6);
    let report = ws.mover.scan.as_ref().expect("scanned").as_ref().expect("the old servers answered");
    assert_eq!((report.found, report.unreadable, report.could_not_ask), (8, 1, 0));
    assert_eq!(ws.mover.dnssec, Some(Dnssec::Off));
}

#[test]
fn old_servers_that_do_not_answer_leave_the_table_to_the_pasted_file() {
    let (mut ws, world) = window();
    open(&mut ws);
    world.silence_old(true);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    assert_eq!(ws.mover.phase, Phase::Review, "the zone is made and the page says why nothing was read");
    assert!(ws.mover.scan.as_ref().is_some_and(Result::is_err));
    assert_eq!(world.account().desk.creates(), 1);
}

#[test]
fn a_pasted_file_adds_the_line_asking_could_not_read_and_lists_what_cannot_be_copied() {
    let (mut ws, _world) = started();
    ws.drafts.move_file = "$ORIGIN shop.example.\n$TTL 3600\n_imaps._tcp IN SRV 0 1 993 mail.shop.example.\n@ IN HINFO \"PC\" \"Linux\"\nother.example. IN A 203.0.113.99\n".to_string();
    press(&mut ws, act(MoveAct::Paste));
    let file = ws.mover.file.as_ref().expect("the file was read");
    assert_eq!((file.lines, file.cannot), (1, 2));
    assert_eq!(ws.mover.to_copy(), 7, "the service line is now a line to copy");
    assert_eq!(saved_step(&ws), Some(CoreStep::Copy));
}

#[test]
fn an_empty_paste_box_asks_for_a_file_and_sends_nothing() {
    let (mut ws, _world) = started();
    ws.drafts.move_file = "   \n".to_string();
    assert!(jobs_of(&mut ws, MoveAct::Paste).is_empty());
    assert_eq!(problem(&ws), Some("azworkspace-move-paste-empty"));
}

// ---- adding the lines ----

#[test]
fn nothing_is_added_before_the_page_that_says_what_is_added_and_its_one_button() {
    let (mut ws, world) = started();
    press(&mut ws, act(MoveAct::AskCopy));
    assert_eq!(ws.mover.phase, Phase::ConfirmCopy);
    assert!(world.account().desk.imports().is_empty(), "the page that says what is added sent nothing");
    press(&mut ws, act(MoveAct::Copy));
    assert_eq!(world.account().desk.imports(), vec![6]);
    assert_eq!(ws.mover.phase, Phase::Review);
    let report = ws.mover.copied.as_ref().expect("copied").as_ref().expect("taken");
    assert_eq!((report.sent, report.added, report.refused), (6, 6, 0));
    assert_eq!(ws.mover.to_copy(), 0);
}

#[test]
fn going_back_from_the_page_that_says_what_is_added_sends_nothing() {
    let (mut ws, world) = started();
    press(&mut ws, act(MoveAct::AskCopy));
    press(&mut ws, act(MoveAct::BackToReview));
    assert_eq!(ws.mover.phase, Phase::Review);
    assert!(world.account().desk.imports().is_empty());
}

#[test]
fn a_second_press_of_the_button_that_adds_the_lines_adds_nothing_more() {
    let (mut ws, _world) = started();
    press(&mut ws, act(MoveAct::AskCopy));
    assert_eq!(jobs_of(&mut ws, MoveAct::Copy), vec!["move".to_string()]);
    assert_eq!(ws.mover.phase, Phase::Copying);
    assert!(jobs_of(&mut ws, MoveAct::Copy).is_empty());
}

#[test]
fn nothing_is_asked_for_when_no_line_is_left_to_copy() {
    let (mut ws, _world) = copied();
    press(&mut ws, act(MoveAct::AskCopy));
    assert_eq!(ws.mover.phase, Phase::Review);
}

#[test]
fn a_type_that_cloudflare_does_not_take_is_listed_as_a_line_that_cannot_be_copied_and_not_sent_again() {
    let (mut ws, world) = window();
    world.account().desk.refuse_type("CAA");
    open(&mut ws);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    press(&mut ws, act(MoveAct::AskCopy));
    press(&mut ws, act(MoveAct::Copy));
    let report = ws.mover.copied.as_ref().expect("copied").as_ref().expect("taken");
    assert_eq!(report.refused, 1);
    assert_eq!(world.account().desk.imports(), vec![6], "one call, and no call after it");
    assert!(ws.mover.ready().is_ok(), "a refused line is shown, and it does not hold the user back");
}

// ---- the way to the name servers ----

#[test]
fn the_way_to_the_name_servers_is_off_while_a_line_is_to_copy() {
    let (mut ws, _world) = started();
    press(&mut ws, act(MoveAct::ToServers));
    assert_eq!(ws.mover.phase, Phase::Review);
    assert_eq!(problem(&ws), Some("azworkspace-move-not-copied"));
}

#[test]
fn dnssec_at_the_registry_stops_the_way_even_when_every_line_is_copied() {
    let (mut ws, world) = window();
    world.set_ds(SHOP, 1);
    open(&mut ws);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    press(&mut ws, act(MoveAct::AskCopy));
    press(&mut ws, act(MoveAct::Copy));
    press(&mut ws, act(MoveAct::ToServers));
    assert_eq!(ws.mover.phase, Phase::Review);
    assert_eq!(problem(&ws), Some("azworkspace-move-dnssec-on"));
    assert_eq!(ws.mover.dnssec, Some(Dnssec::On(1)));
    // the user turns DNSSEC off at the seller, and looks again
    world.set_ds(SHOP, 0);
    press(&mut ws, act(MoveAct::CheckAgain));
    assert_eq!(ws.mover.dnssec, Some(Dnssec::Off));
    press(&mut ws, act(MoveAct::ToServers));
    assert_eq!(ws.mover.phase, Phase::Servers);
}

#[test]
fn the_page_of_the_name_servers_holds_the_new_ones_and_the_old_ones_and_changes_nothing() {
    let (ws, world) = at_servers();
    assert_eq!(ws.mover.phase, Phase::Servers);
    let new = ws.mover.new_servers();
    assert_eq!(new.len(), 2);
    assert!(new.iter().all(|host| host.ends_with(".ns.cloudflare.com")));
    assert_eq!(ws.mover.old_servers(), names(&OLD_SERVERS));
    assert_eq!(world.account().desk.delegations().get(SHOP), names(&OLD_SERVERS), "the registry is the seller's: the app never changes it");
    assert_eq!(saved_step(&ws), Some(CoreStep::NameServers));
}

#[test]
fn going_back_to_the_lines_from_the_name_servers_is_possible_until_the_user_says_i_changed_them() {
    let (mut ws, _world) = at_servers();
    press(&mut ws, act(MoveAct::BackToReview));
    assert_eq!(ws.mover.phase, Phase::Review);
    assert_eq!(ws.mover.session.as_ref().map(|session| session.step), Some(CoreStep::Review));
    let (mut ws, _world) = waiting();
    press(&mut ws, act(MoveAct::BackToReview));
    assert_eq!(ws.mover.phase, Phase::Waiting, "after the change the way to the lines is shut");
}

// ---- the wait ----

#[test]
fn i_changed_them_starts_the_wait_and_asks_cloudflare_nothing_while_the_registry_shows_the_old_servers() {
    let (ws, world) = waiting();
    assert_eq!(ws.mover.phase, Phase::Waiting);
    assert_eq!(ws.mover.wait, Some(Wait::Old { seen: names(&OLD_SERVERS) }));
    assert_eq!(world.account().desk.checks(), 0);
    assert_eq!(ws.mover.session.as_ref().map(|session| session.step), Some(CoreStep::Wait));
    assert!(ws.mover.session.as_ref().is_some_and(|session| session.switched_at.is_some()));
    assert_eq!(saved_step(&ws), Some(CoreStep::Wait));
}

#[test]
fn a_second_press_of_i_changed_them_does_nothing() {
    let (mut ws, _world) = at_servers();
    assert_eq!(jobs_of(&mut ws, MoveAct::Switched), vec!["move".to_string()]);
    assert!(jobs_of(&mut ws, MoveAct::Switched).is_empty());
}

#[test]
fn i_changed_them_is_not_possible_before_the_page_of_the_name_servers_or_while_a_line_is_to_copy() {
    let (mut ws, _world) = started();
    assert!(jobs_of(&mut ws, MoveAct::Switched).is_empty());
    assert_eq!(ws.mover.phase, Phase::Review);
}

#[test]
fn the_look_asks_cloudflare_to_check_once_and_not_again_within_the_hour() {
    let (mut ws, world) = at_servers();
    world.account().desk.activate_at_check(5);
    assert!(world.switch_to_cloudflare(SHOP));
    press(&mut ws, act(MoveAct::Switched));
    assert_eq!(ws.mover.wait, Some(Wait::New { asked: true }));
    assert_eq!(world.account().desk.checks(), 1);
    press(&mut ws, act(MoveAct::Look));
    assert_eq!(ws.mover.wait, Some(Wait::New { asked: false }));
    assert_eq!(world.account().desk.checks(), 1, "the app asked once");
    assert_eq!(world.account().desk.too_soon(), 0, "and Cloudflare never had to say that it was too soon");
    ws.services.mover.pace.sleep(3_601);
    press(&mut ws, act(MoveAct::Look));
    assert_eq!(world.account().desk.checks(), 2, "an hour later the app asks again");
    assert_eq!(world.account().desk.too_soon(), 0);
}

#[test]
fn when_cloudflare_says_active_every_line_is_asked_at_the_new_servers_and_a_line_with_another_value_shows() {
    let (mut ws, world) = at_servers();
    assert!(world.switch_to_cloudflare(SHOP));
    press(&mut ws, act(MoveAct::Switched));
    assert_eq!(ws.mover.phase, Phase::Verify);
    assert_eq!(saved_step(&ws), Some(CoreStep::Verify));
    let verification = ws.mover.verification.as_ref().expect("the lines were asked");
    assert_eq!(verification.rows.len(), 8);
    let wrong: Vec<&str> = verification.rows.iter().filter(|row| row.state != State::Found).map(|row| row.name.as_str()).collect();
    assert_eq!(wrong, vec!["mail.shop.example"], "the mail address is the one the scan of Cloudflare had wrong");
    assert_eq!(ws.mover.phase, Phase::Verify, "the move is not done while a line is wrong");
}

#[test]
fn the_move_is_done_when_every_line_is_found_and_the_card_remembers() {
    let (mut ws, world) = window();
    world.account().desk.quick_scan(SHOP, &[("A", SHOP, "203.0.113.80", None), ("A", "mail.shop.example", "203.0.113.7", None)]);
    open(&mut ws);
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::Start));
    press(&mut ws, act(MoveAct::AskCopy));
    press(&mut ws, act(MoveAct::Copy));
    press(&mut ws, act(MoveAct::ToServers));
    assert!(world.switch_to_cloudflare(SHOP));
    press(&mut ws, act(MoveAct::Switched));
    assert_eq!(ws.mover.phase, Phase::Done);
    assert_eq!(ws.mover.known.get(SHOP), Some(&CoreStep::Done));
    assert_eq!(saved_step(&ws), Some(CoreStep::Done));
    assert!(ws.activity.iter().any(|line| line.words.key == "azworkspace-move-log-done"), "the activity list says it");
}

// ---- the way back ----

#[test]
fn go_back_needs_its_own_page_first_and_can_be_cancelled() {
    let (mut ws, _world) = waiting();
    press(&mut ws, act(MoveAct::Back));
    assert_eq!(ws.mover.phase, Phase::Waiting, "the button of the page that says what it does is not on this page");
    press(&mut ws, act(MoveAct::AskBack));
    assert_eq!(ws.mover.phase, Phase::ConfirmBack);
    press(&mut ws, act(MoveAct::CancelBack));
    assert_eq!(ws.mover.phase, Phase::Waiting);
    assert_ne!(saved_step(&ws), Some(CoreStep::GoneBack));
}

#[test]
fn go_back_is_not_offered_before_the_name_servers_page() {
    let (mut ws, _world) = started();
    press(&mut ws, act(MoveAct::AskBack));
    assert_eq!(ws.mover.phase, Phase::Review);
}

#[test]
fn go_back_shows_the_old_servers_and_never_touches_the_zone_or_the_registry() {
    let (mut ws, world) = waiting();
    press(&mut ws, act(MoveAct::AskBack));
    press(&mut ws, act(MoveAct::Back));
    assert_eq!(ws.mover.phase, Phase::Back);
    assert_eq!(ws.mover.old_servers(), names(&OLD_SERVERS));
    assert!(world.account().dns.zone_info(SHOP).is_some(), "the zone at Cloudflare stays");
    assert_eq!(world.account().desk.delegations().get(SHOP), names(&OLD_SERVERS), "the registry is not changed by the app");
    assert_eq!(saved_step(&ws), Some(CoreStep::GoneBack));
    assert_eq!(world.account().desk.creates(), 1);
}

#[test]
fn start_again_after_going_back_reuses_the_zone_and_makes_no_second_one() {
    let (mut ws, world) = waiting();
    press(&mut ws, act(MoveAct::AskBack));
    press(&mut ws, act(MoveAct::Back));
    press(&mut ws, act(MoveAct::Again));
    assert_eq!(ws.mover.phase, Phase::Intro);
    assert!(ws.mover.key_kept, "the key is still in the key store");
    press(&mut ws, act(MoveAct::Start));
    assert_eq!(ws.mover.phase, Phase::Review);
    assert_eq!(world.account().desk.creates(), 1, "the zone that was made is reused");
}

// ---- after a restart ----

#[test]
fn the_saved_state_brings_the_wait_back_after_a_restart() {
    let (mut ws, _world) = waiting();
    press(&mut ws, act(MoveAct::Close));
    ws.mover = MoveUi::default();
    open(&mut ws);
    assert_eq!(ws.mover.phase, Phase::Waiting);
    assert!(ws.mover.key_kept);
    assert_eq!(ws.mover.known.get(SHOP), Some(&CoreStep::Wait));
    assert!(ws.mover.review.is_some(), "the table is read from Cloudflare again");
    assert_eq!(ws.mover.old_servers(), names(&OLD_SERVERS));
}

#[test]
fn opening_a_move_that_is_open_shows_it_and_reads_nothing_again() {
    let (mut ws, _world) = waiting();
    press(&mut ws, act(MoveAct::Close));
    assert!(jobs_of(&mut ws, MoveAct::Open(SHOP.to_string())).is_empty());
    assert_eq!(ws.sheet, Sheet::Move(MoveSheet::Run));
    assert_eq!(ws.mover.phase, Phase::Waiting);
}

#[test]
fn a_domain_that_is_not_in_the_workspace_cannot_be_moved() {
    let (mut ws, _world) = window();
    assert!(jobs_of(&mut ws, MoveAct::Open("nowhere.example".to_string())).is_empty());
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-move-no-domain"));
}

// ---- the key ----

#[test]
fn a_new_key_is_checked_and_replaces_the_one_in_the_key_store() {
    let (mut ws, _world) = waiting();
    ws.services.keyring.delete(KEY_ENTRY).expect("deleted");
    ws.mover.key_kept = false;
    key_in(&mut ws, WRONG_KEY);
    press(&mut ws, act(MoveAct::SaveKey));
    assert!(!ws.mover.key_kept, "a key that Cloudflare does not accept is not kept");
    assert_eq!(ws.services.keyring.get(KEY_ENTRY).expect("readable"), None);
    assert!(ws.mover.problem.is_some());
    key_in(&mut ws, SAMPLE_CF_TOKEN);
    press(&mut ws, act(MoveAct::SaveKey));
    assert!(ws.mover.key_kept);
    assert!(ws.mover.problem.is_none());
    assert!(ws.drafts.move_key.0.is_empty());
    assert_eq!(ws.services.keyring.get(KEY_ENTRY).expect("readable").as_deref(), Some(SAMPLE_CF_TOKEN));
}

// ---- the timer ----

#[test]
fn the_timer_looks_every_half_minute_while_the_wait_is_open_and_never_in_a_sample_run() {
    let (mut ws, _world) = waiting();
    assert_eq!(due(&ws, now() + 3_600), None, "a sample run looks only when the user presses");
    ws.services.sample_dns = None;
    ws.mover.looked_at = 1_000;
    assert_eq!(due(&ws, 1_029), None);
    assert_eq!(due(&ws, 1_030), Some(MoveAct::Look));
    ws.running = 1;
    assert_eq!(due(&ws, 5_000), None, "not while work runs");
    ws.running = 0;
    ws.mover.phase = Phase::Review;
    assert_eq!(due(&ws, 5_000), None, "only the wait looks by itself");
}

// ---- the card ----

#[test]
fn the_card_is_offered_for_names_that_are_not_at_cloudflare_and_not_for_names_that_are() {
    let (mut ws, _world) = window();
    let limits = ws.limits.clone();
    let _added = ws.workspace.add_domain(CASE_CONNECT, &limits);
    for domain in [SHOP, CASE_CONNECT] {
        ws.domain_view(domain);
        let services = ws.services.clone();
        let answer = ws_jobs::run(WsJob::Discover { domain: domain.to_string(), services }, &ws.limits);
        ws_jobs::apply(&mut ws, answer);
    }
    assert!(offered(&ws, SHOP), "the names of the shop are at GoDaddy");
    assert!(!offered(&ws, CASE_CONNECT), "the names of the other domain are at Cloudflare already");
    assert!(!offered(&ws, "unknown.example"), "a domain nobody looked at is not offered");
    ws.mover.known.insert("unknown.example".to_string(), CoreStep::Wait);
    assert!(offered(&ws, "unknown.example"), "a move that is known is always offered");
}

/// The sheet was closed while the work ran: its answer was thrown away, and with it that the state of the move is not on the disk.
#[test]
fn what_went_wrong_after_the_sheet_was_closed_is_told() {
    let (mut ws, _world) = started();
    let why = Words::new("azworkspace-move-session-write");
    ws.mover.domain = "another.example".to_string();
    for answer in [
        Answer::Kept { domain: SHOP.to_string(), saved: Err(why.clone()) },
        Answer::KeyKept { domain: SHOP.to_string(), result: Err(why.clone()) },
        Answer::Failed { domain: SHOP.to_string(), why: why.clone(), phase: None },
    ] {
        ws.notice = None;
        let next = apply(&mut ws, answer);
        assert!(next.jobs.is_empty());
        assert_eq!((ws.notice.as_ref(), ws.mover.problem.as_ref()), (Some(&why), None), "not on the sheet of another domain");
        assert_eq!(ws.activity.first().map(|line| &line.words), Some(&why));
    }
    ws.notice = None;
    apply(&mut ws, Answer::Kept { domain: SHOP.to_string(), saved: Ok(()) });
    assert_eq!(ws.notice, None);

    // the sheet of this domain: closed, the window says it; open, the sheet does
    ws.mover.domain = SHOP.to_string();
    let failed = |phase| Answer::Failed { domain: SHOP.to_string(), why: why.clone(), phase };
    ws.sheet = Sheet::None;
    apply(&mut ws, failed(None));
    assert_eq!((ws.notice.take().as_ref(), ws.mover.problem.take().as_ref()), (Some(&why), Some(&why)));
    ws.sheet = Sheet::Move(MoveSheet::Run);
    apply(&mut ws, failed(None));
    assert_eq!((ws.notice.as_ref(), ws.mover.problem.as_ref()), (None, Some(&why)));
}
