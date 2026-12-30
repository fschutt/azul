//! Port 25: what the look says, what the page does with it, the ticket and its text, and the one
//! call that sends it. The key store, the server and the web are stand-ins; nothing here reaches a
//! provider, and a test that sends counts the calls.

use std::sync::{Arc, Mutex};

use azul_appkit::azlin_config::AzlinConfig;
use azul_storage::{
    testing::TempDir,
    transport::{HttpCall, HttpReply, Method, Transport},
};
use azworkspace_core::{
    admin_model::sample,
    stalwart_plan::Secret,
    vm::{model::ProviderId as VmProvider, token::{entry_name, TokenVault}},
};

use super::*;
use crate::{
    ws_e2e::made_key,
    ws_fakes::{Offline, SampleHttp, SampleSsh},
    ws_mail_fakes::{Port25Sample, SAMPLE_TICKET},
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

/// The sample workspace with the key of its mail server, as a sample run has it: nothing is written.
fn window() -> Ws {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    Ws::with(PathBuf::from(NOWHERE), workspace, Limits::default(), Services::sample(), None)
}

fn window_saying(what: Port25Sample) -> Ws {
    let mut ws = window();
    ws.services.ssh = Arc::new(SampleSsh::with_port25(what));
    ws
}

/// A window that writes its state into `dir`, as a real run does (the server is still a stand-in).
fn window_writing(dir: &TempDir, what: Port25Sample) -> Ws {
    let mut ws = window_saying(what);
    ws.dir = dir.0.clone();
    ws.services.sample_dns = None;
    ws
}

/// A web that writes down every call and answers as the sample providers do.
#[derive(Default)]
struct Tap {
    inner: SampleHttp,
    calls: Mutex<Vec<HttpCall>>,
}

impl Transport for Tap {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().expect("the list").push(call.clone());
        self.inner.send(call)
    }
}

impl Tap {
    fn posts(&self) -> Vec<HttpCall> {
        self.calls.lock().expect("the list").iter().filter(|c| c.method == Method::Post).cloned().collect()
    }
}

/// A press with the work done at once, as the worker does it. The effects that are not work are
/// returned.
fn press(ws: &mut Ws, what: Port25Act) -> Vec<Effect> {
    let mut others = Vec::new();
    let mut queue: Vec<WsJob> = Vec::new();
    for effect in crate::ws_actions::reduce(ws, act(what)) {
        match effect {
            Effect::Job(job) => queue.push(*job),
            other => others.push(other),
        }
    }
    while let Some(next_job) = queue.pop() {
        let answer = ws_jobs::run(next_job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        let next = ws_jobs::apply(ws, answer);
        ws.running += next.jobs.len();
        queue.extend(next.jobs);
    }
    others
}

fn pick(ws: &mut Ws, id: &str) {
    press(ws, Port25Act::Provider(Some(id.to_string())));
}

fn now() -> u64 {
    azul_appkit::update::unix_now()
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

fn linode() -> &'static Unblock {
    unblock::of("linode").expect("a row")
}

/// A shut port, Linode picked, the name in the ticket.
fn linode_window() -> Ws {
    let mut ws = window_saying(Port25Sample::Shut);
    ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
    press(&mut ws, Port25Act::Probe);
    pick(&mut ws, "linode");
    ws
}

// ---- the look ----

#[test]
fn a_shut_port_is_said_calmly_and_leaves_one_line_for_the_overview() {
    let mut ws = window_saying(Port25Sample::Shut);
    assert_eq!(shown(&ws), Shown::NotLooked);
    assert!(lines(&ws).is_empty());
    press(&mut ws, Port25Act::Probe);
    assert_eq!(shown(&ws), Shown::Shut);
    let found = lines(&ws);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].words.key, "azworkspace-port25-line-shut");
    assert!(matches!(found[0].level, Level::Warn));
    assert!(found[0].fix.is_none());
    assert_eq!(ws.running, 0);
    // the line is among the lines of the window
    assert!(ws.lines().iter().any(|l| l.id.starts_with("port25:")));
}

#[test]
fn an_open_port_and_an_unclear_look_leave_no_line() {
    for (what, want) in [(Port25Sample::Open, Shown::Open), (Port25Sample::Unclear, Shown::Unclear)] {
        let mut ws = window_saying(what);
        press(&mut ws, Port25Act::Probe);
        assert_eq!(shown(&ws), want);
        assert!(lines(&ws).is_empty(), "{want:?}");
    }
}

#[test]
fn a_look_that_cannot_tell_does_not_replace_one_that_could() {
    let mut ws = window_saying(Port25Sample::Shut);
    press(&mut ws, Port25Act::Probe);
    ws.services.ssh = Arc::new(SampleSsh::with_port25(Port25Sample::Unclear));
    press(&mut ws, Port25Act::Probe);
    assert_eq!(shown(&ws), Shown::Shut, "the earlier answer stands");
}

#[test]
fn a_server_that_cannot_be_reached_is_a_failed_look_and_saves_no_verdict() {
    let mut ws = window_saying(Port25Sample::Down);
    press(&mut ws, Port25Act::Probe);
    match shown(&ws) {
        Shown::Failed(words) => assert_eq!(words.key, "azworkspace-ssh-unreachable"),
        other => panic!("{other:?}"),
    }
    assert!(saved_for(&ws).port25.last.is_none());
    assert!(lines(&ws).is_empty());
}

#[test]
fn without_a_mail_server_with_its_key_nothing_runs_and_the_notice_says_why() {
    let mut ws = window();
    ws.workspace.servers[0].key = None;
    let effects = crate::ws_actions::reduce(&mut ws, act(Port25Act::Probe));
    assert!(effects.is_empty());
    assert_eq!(ws.running, 0);
    assert_eq!(notice(&ws), Some("azworkspace-port25-needs-server"));
}

// ---- the state that is kept ----

#[test]
fn the_state_is_written_in_the_workspace_folder_and_read_back_by_a_new_window() {
    let dir = TempDir::create();
    let mut ws = window_writing(&dir, Port25Sample::Shut);
    ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
    press(&mut ws, Port25Act::Probe);
    pick(&mut ws, "linode");
    press(&mut ws, Port25Act::Filed);
    let read = load(&dir.0);
    assert_eq!(read.provider.as_deref(), Some("linode"));
    assert!(read.port25.filed_at.is_some());
    assert!(matches!(read.port25.last, Some((_, Port25Verdict::Shut))));
    assert_eq!(read.server, ws.workspace.servers[0].id);
    assert_eq!(Port25Ui::open(&dir.0).saved, read);
    // no key and no text of a ticket is in the file
    let text = std::fs::read_to_string(dir.0.join(FILE)).expect("the file");
    assert!(!text.contains("Lovelace") && !text.contains("token"), "{text}");
}

#[test]
fn a_sample_run_writes_nothing() {
    let mut ws = window_saying(Port25Sample::Shut);
    assert!(keep_job(&ws).is_none());
    press(&mut ws, Port25Act::Probe);
    press(&mut ws, Port25Act::Filed);
    assert!(keep_job(&ws).is_none());
}

#[test]
fn a_file_that_is_missing_garbled_too_big_or_of_another_layout_is_no_state() {
    let dir = TempDir::create();
    assert_eq!(load(&dir.0), Saved::default());
    let path = dir.0.join(FILE);
    std::fs::write(&path, "not json").expect("written");
    assert_eq!(load(&dir.0), Saved::default());
    std::fs::write(&path, vec![b' '; usize::try_from(FILE_MAX).expect("a size") + 1]).expect("written");
    assert_eq!(load(&dir.0), Saved::default());
    let other = Saved { fmt_ver: FMT + 1, ..Saved::default() };
    std::fs::write(&path, serde_json::to_string(&other).expect("json")).expect("written");
    assert_eq!(load(&dir.0), Saved::default());
    // a provider that is not in the table is dropped, the rest stays
    let odd = Saved { provider: Some("no-such-provider".to_string()), server: "srv-1".to_string(), ..Saved::default() };
    std::fs::write(&path, serde_json::to_string(&odd).expect("json")).expect("written");
    let read = load(&dir.0);
    assert_eq!((read.provider, read.server.as_str()), (None, "srv-1"));
}

#[test]
fn a_state_of_another_server_is_not_this_servers() {
    let mut ws = window_saying(Port25Sample::Shut);
    press(&mut ws, Port25Act::Probe);
    pick(&mut ws, "linode");
    ws.workspace.servers[0].id = "srv-other".to_string();
    assert_eq!(shown(&ws), Shown::NotLooked);
    assert!(provider(&ws).is_none());
    assert!(lines(&ws).is_empty());
}

// ---- the ticket and what can be done with it ----

#[test]
fn the_provider_is_picked_from_the_table_and_can_be_changed() {
    let mut ws = window();
    assert!(provider(&ws).is_none());
    pick(&mut ws, "linode");
    assert_eq!(provider(&ws).map(|e| e.id), Some("linode"));
    pick(&mut ws, "no-such-provider");
    assert!(provider(&ws).is_none());
    pick(&mut ws, "hetzner");
    assert_eq!(provider(&ws).map(|e| e.id), Some("hetzner"));
    press(&mut ws, Port25Act::Provider(None));
    assert!(provider(&ws).is_none());
}

#[test]
fn the_ticket_uses_the_default_purpose_until_one_is_typed_and_a_provider_that_asks_for_a_name_gets_one() {
    let mut ws = window();
    let error = compose(&ws, linode()).expect_err("Linode asks for a name");
    assert_eq!(error.key, "azworkspace-vm-ticket-need-name");
    ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
    let ticket = compose(&ws, linode()).expect("a ticket");
    assert!(ticket.body.contains(DEFAULT_PURPOSE) && ticket.body.contains("Ada Lovelace"), "{}", ticket.body);
    assert!(ticket.body.contains("203.0.113.7"), "the address of the server is in it");
    ws.drafts.mail.set(MailField::Purpose, "Mail for my bakery");
    ws.drafts.mail.set(MailField::Volume, "1,200");
    let ticket = compose(&ws, linode()).expect("a ticket");
    assert!(ticket.body.contains("Mail for my bakery") && ticket.body.contains("1200 messages"), "{}", ticket.body);
    assert!(!ticket.body.contains(DEFAULT_PURPOSE));
}

#[test]
fn the_volume_is_read_from_the_digits_and_capped() {
    assert_eq!(volume_of("200"), Some(200));
    assert_eq!(volume_of("about 40 a day"), Some(40));
    assert_eq!(volume_of("0"), None);
    assert_eq!(volume_of(""), None);
    assert_eq!(volume_of("99999999999"), Some(999_999), "six digits at most");
}

#[test]
fn copying_the_ticket_puts_the_subject_and_the_text_on_the_clipboard() {
    let mut ws = window();
    ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
    pick(&mut ws, "linode");
    let effects = press(&mut ws, Port25Act::CopyTicket);
    let Some(Effect::CopySays(text, says)) = effects.first() else { panic!("{effects:?}") };
    let ticket = compose(&ws, linode()).expect("a ticket");
    assert_eq!(text, &format!("{}\n\n{}", ticket.subject, ticket.body));
    assert_eq!(says.key, "azworkspace-port25-copied");
    assert_ne!(notice(&ws), Some("azworkspace-port25-copied"), "the clipboard has not answered yet");
    // no provider: nothing to copy
    let mut bare = window();
    assert!(press(&mut bare, Port25Act::CopyTicket).is_empty());
    assert_eq!(notice(&bare), Some("azworkspace-port25-no-ticket"));
}

#[test]
fn the_support_page_opens_only_as_https() {
    let mut ws = window();
    pick(&mut ws, "linode");
    match press(&mut ws, Port25Act::OpenSupport).as_slice() {
        [Effect::OpenUrl(url)] => assert!(url.starts_with("https://"), "{url}"),
        other => panic!("{other:?}"),
    }
    for row in unblock::TABLE.iter() {
        let mut ws = window();
        pick(&mut ws, row.id);
        for effect in press(&mut ws, Port25Act::OpenSupport) {
            if let Effect::OpenUrl(url) = effect {
                assert!(url.starts_with("https://"), "{}: {url}", row.id);
            }
        }
    }
}

#[test]
fn i_filed_it_waits_four_hours_and_can_be_taken_back() {
    let dir = TempDir::create();
    let mut ws = window_writing(&dir, Port25Sample::Shut);
    press(&mut ws, Port25Act::Probe);
    press(&mut ws, Port25Act::Filed);
    assert_eq!(lines(&ws)[0].words.key, "azworkspace-port25-line-waiting");
    assert_eq!(notice(&ws), Some("azworkspace-port25-filed-now"));
    let filed = u64::try_from(saved_for(&ws).port25.filed_at.expect("filed")).expect("a time");
    let four_hours = 4 * 3600;
    // right after: no look; after four hours: a look
    assert!(!due(&ws, filed + 60));
    assert!(!due(&ws, filed + four_hours - 60));
    assert!(due(&ws, filed + four_hours + 60));
    // never while something runs or the first setup is open
    ws.running = 1;
    assert!(!due(&ws, filed + four_hours + 60));
    ws.running = 0;
    ws.onboarding_open = true;
    assert!(!due(&ws, filed + four_hours + 60));
    ws.onboarding_open = false;
    // taken back: the old line again and no look
    press(&mut ws, Port25Act::NotFiled);
    assert!(saved_for(&ws).port25.filed_at.is_none());
    assert_eq!(lines(&ws)[0].words.key, "azworkspace-port25-line-shut");
    assert!(!due(&ws, filed + 10 * 3600));
}

#[test]
fn the_look_gives_up_after_thirty_days_and_stops_when_the_port_is_open() {
    let dir = TempDir::create();
    let mut ws = window_writing(&dir, Port25Sample::Shut);
    press(&mut ws, Port25Act::Probe);
    press(&mut ws, Port25Act::Filed);
    let filed = u64::try_from(saved_for(&ws).port25.filed_at.expect("filed")).expect("a time");
    let day = 86_400;
    assert!(due(&ws, filed + 29 * day));
    assert!(!due(&ws, filed + 31 * day));
    ws.services.ssh = Arc::new(SampleSsh::with_port25(Port25Sample::Open));
    press(&mut ws, Port25Act::Probe);
    assert_eq!(shown(&ws), Shown::Open);
    assert!(!due(&ws, filed + 5 * 3600));
    assert!(lines(&ws).is_empty());
}

#[test]
fn a_sample_run_never_looks_by_itself() {
    let mut ws = window_saying(Port25Sample::Shut);
    press(&mut ws, Port25Act::Probe);
    press(&mut ws, Port25Act::Filed);
    assert!(!due(&ws, now() + 10 * 3600));
}

// ---- sending the ticket for the user ----

#[test]
fn only_linode_vultr_and_ovhcloud_get_the_sheet_and_the_others_get_the_notice() {
    for row in unblock::TABLE.iter() {
        let mut ws = window();
        ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
        pick(&mut ws, row.id);
        press(&mut ws, Port25Act::OpenTicket);
        let can = matches!(row.id, "linode" | "vultr" | "ovhcloud");
        assert_eq!(matches!(ws.sheet, Sheet::Mail(MailSheet::Ticket)), can, "{}: {:?}", row.id, notice(&ws));
        assert_eq!(ws.mail_ui.port25.snapshot.is_some(), can, "{}", row.id);
        if !can {
            assert_eq!(notice(&ws), Some("azworkspace-port25-send-none"), "{}", row.id);
        }
    }
}

#[test]
fn a_provider_that_asks_for_a_name_does_not_open_the_sheet_until_there_is_one() {
    let mut ws = window();
    pick(&mut ws, "linode");
    press(&mut ws, Port25Act::OpenTicket);
    assert!(matches!(ws.sheet, Sheet::None));
    assert_eq!(notice(&ws), Some("azworkspace-vm-ticket-need-name"));
}

#[test]
fn the_sheet_asks_the_key_store_and_says_whether_a_key_is_there_and_which() {
    let mut ws = linode_window();
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!((ws.mail_ui.port25.step.clone(), ws.mail_ui.port25.key), (Step::Ready, KeyView::Missing));
    // the key of an earlier version for its servers is found and said to be that
    ws.services.keyring.set(&entry_name(VmProvider::Linode), "order-token-AAAA1111").expect("saved");
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Found(Source::Servers));
    // a key made for tickets wins
    ws.services.keyring.set(&port25_ticket::entry_name(linode()), "ticket-token-BBBB2222").expect("set");
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Found(Source::Ticket));
}

#[test]
fn a_key_that_is_typed_is_kept_in_the_key_store_and_cleared_from_the_fields_at_once() {
    let mut ws = linode_window();
    press(&mut ws, Port25Act::OpenTicket);
    ws.drafts.mail.set(MailField::Token, "typed-token-CCCC3333");
    // the reducer clears the field before the worker has answered
    let effects = crate::ws_actions::reduce(&mut ws, act(Port25Act::SaveKey));
    assert!(ws.drafts.mail.get(MailField::Token).is_empty());
    assert!(matches!(effects.as_slice(), [Effect::Job(_)]));
    let shown_text = format!("{:?} {:?}", ws.drafts.mail, ws.mail_ui);
    assert!(!shown_text.contains("typed-token-CCCC3333"), "{shown_text}");
    // the worker keeps it
    let Some(Effect::Job(job)) = effects.into_iter().next() else { panic!("a job") };
    let answer = ws_jobs::run(*job, &ws.limits);
    ws.running = ws.running.saturating_sub(1);
    let next = ws_jobs::apply(&mut ws, answer);
    ws.running += next.jobs.len();
    assert_eq!(ws.services.keyring.get("azworkspace/ticket-key/linode").expect("reads").as_deref(), Some("typed-token-CCCC3333"));
    assert_eq!(notice(&ws), Some("azworkspace-port25-key-saved"));
    assert_eq!(next.jobs.len(), 1, "the key is looked up again to show where it came from");
}

#[test]
fn a_key_with_a_space_is_refused_and_nothing_is_stored() {
    let mut ws = linode_window();
    press(&mut ws, Port25Act::OpenTicket);
    ws.drafts.mail.set(MailField::Token, "two words");
    let effects = crate::ws_actions::reduce(&mut ws, act(Port25Act::SaveKey));
    assert!(effects.is_empty());
    assert_eq!(notice(&ws), Some("azworkspace-vm-token-shape"));
    assert!(ws.services.keyring.get("azworkspace/ticket-key/linode").expect("reads").is_none());
}

#[test]
fn forgetting_the_key_for_tickets_brings_back_the_key_of_the_servers() {
    let mut ws = linode_window();
    ws.services.keyring.set(&entry_name(VmProvider::Linode), "order-token-AAAA1111").expect("saved");
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Found(Source::Ticket));
    press(&mut ws, Port25Act::ForgetKey);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Found(Source::Servers));
    assert!(ws.services.keyring.get("azworkspace/ticket-key/linode").expect("reads").is_none());
    assert!(TokenVault::new(ws.services.keyring.as_ref()).load(VmProvider::Linode).expect("reads").is_some());
    assert_eq!(notice(&ws), Some("azworkspace-port25-key-forgotten"));
}

#[test]
fn nothing_is_sent_without_the_press_and_the_press_sends_once() {
    let mut ws = linode_window();
    let tap = Arc::new(Tap::default());
    ws.services.http = tap.clone();
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    // opening the sheet and looking at the key make no ticket call
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.step, Step::Ready);
    assert!(tap.posts().is_empty());
    // the press sends
    press(&mut ws, Port25Act::Send);
    assert_eq!(ws.mail_ui.port25.step, Step::Sent(SAMPLE_TICKET.to_string()));
    assert_eq!(tap.posts().len(), 1);
    // a second press does nothing
    press(&mut ws, Port25Act::Send);
    assert_eq!(tap.posts().len(), 1);
    // the app marks the ticket as filed and remembers its number
    let saved = saved_for(&ws);
    assert!(saved.port25.filed_at.is_some());
    assert_eq!(saved.sent.as_ref().map(|s| s.id.as_str()), Some(SAMPLE_TICKET));
    assert_eq!(saved.provider.as_deref(), Some("linode"));
    let post = &tap.posts()[0];
    assert!(post.url.ends_with("api.linode.com/v4/support/tickets"), "{}", post.url);
    let auth = post.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.as_str());
    assert_eq!(auth, Some("Bearer ticket-token-BBBB2222"));
    // the key is in the header and nowhere else
    assert!(!String::from_utf8_lossy(&post.body).contains("ticket-token-BBBB2222"));
}

#[test]
fn a_press_before_the_preview_or_without_a_key_sends_nothing() {
    let mut ws = linode_window();
    let tap = Arc::new(Tap::default());
    ws.services.http = tap.clone();
    press(&mut ws, Port25Act::Send);
    assert!(tap.posts().is_empty(), "no sheet yet");
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Missing);
    press(&mut ws, Port25Act::Send);
    assert!(tap.posts().is_empty(), "no key");
    assert_eq!(ws.mail_ui.port25.step, Step::Ready);
}

#[test]
fn what_the_preview_showed_is_what_is_sent_even_when_the_fields_change_behind_the_sheet() {
    let mut ws = linode_window();
    let tap = Arc::new(Tap::default());
    ws.services.http = tap.clone();
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    ws.drafts.mail.set(MailField::Purpose, "Mail for my bakery");
    press(&mut ws, Port25Act::OpenTicket);
    ws.drafts.mail.set(MailField::Purpose, "Something else entirely");
    press(&mut ws, Port25Act::Send);
    let body = String::from_utf8_lossy(&tap.posts()[0].body).into_owned();
    assert!(body.contains("Mail for my bakery") && !body.contains("Something else"), "{body}");
}

#[test]
fn a_ticket_that_may_have_arrived_is_not_sent_again_by_a_second_press() {
    let mut ws = linode_window();
    ws.services.http = Arc::new(Offline);
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    press(&mut ws, Port25Act::OpenTicket);
    press(&mut ws, Port25Act::Send);
    match &ws.mail_ui.port25.step {
        Step::Failed(words) => assert_eq!(words.key, "azworkspace-port25-send-lost"),
        other => panic!("{other:?}"),
    }
    assert!(saved_for(&ws).sent.is_none(), "nothing is recorded as sent");
    assert!(saved_for(&ws).port25.filed_at.is_none());
    let tap = Arc::new(Tap::default());
    ws.services.http = tap.clone();
    press(&mut ws, Port25Act::Send);
    assert!(tap.posts().is_empty(), "the sheet has to be opened again first");
}

#[test]
fn closing_the_sheet_clears_what_was_typed_for_a_key() {
    let mut ws = linode_window();
    press(&mut ws, Port25Act::OpenTicket);
    ws.drafts.mail.set(MailField::Token, "typed-token-CCCC3333");
    ws.drafts.mail.set(MailField::OvhSecret, "typed-secret-DDDD4444");
    press(&mut ws, Port25Act::CloseTicket);
    assert!(ws.drafts.mail.get(MailField::Token).is_empty() && ws.drafts.mail.get(MailField::OvhSecret).is_empty());
    assert!(matches!(ws.sheet, Sheet::None));
    assert!(ws.mail_ui.port25.snapshot.is_none());
}

#[test]
fn ovhcloud_keeps_three_values_and_sends_the_signed_call() {
    let mut ws = window_saying(Port25Sample::Shut);
    let tap = Arc::new(Tap::default());
    ws.services.http = tap.clone();
    pick(&mut ws, "ovhcloud");
    press(&mut ws, Port25Act::OpenTicket);
    assert_eq!(ws.mail_ui.port25.key, KeyView::Missing);
    ws.drafts.mail.set(MailField::OvhApp, "app-key-1234");
    ws.drafts.mail.set(MailField::OvhSecret, "app-secret-5678");
    ws.drafts.mail.set(MailField::OvhConsumer, "consumer-key-9012");
    press(&mut ws, Port25Act::SaveKey);
    for field in [MailField::OvhApp, MailField::OvhSecret, MailField::OvhConsumer] {
        assert!(ws.drafts.mail.get(field).is_empty(), "{field:?}");
    }
    assert_eq!(ws.mail_ui.port25.key, KeyView::Found(Source::Ticket));
    press(&mut ws, Port25Act::Send);
    assert_eq!(ws.mail_ui.port25.step, Step::Sent(SAMPLE_TICKET.to_string()));
    let posts = tap.posts();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].url.ends_with("/v1/support/tickets/create"), "{}", posts[0].url);
    assert!(posts[0].headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("x-ovh-signature") && v.starts_with("$1$")));
}

// ---- the page and the sheet ----

fn manager(ws: Ws) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws = ws;
    m
}

fn card_dom(m: &Manager) -> Dom {
    pieces::column("", card_of(m, &RefAny::new(())))
}

fn sheet_dom(ws: &Ws) -> Dom {
    sheet(ws, &RefAny::new(()))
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

#[test]
fn the_card_before_the_first_look_has_the_button_and_no_help() {
    let _words = crate::l10n::in_english();
    let m = manager(window_saying(Port25Sample::Shut));
    let dom = card_dom(&m);
    has(&dom, &["workspace-port25", "workspace-port25-status", "workspace-port25-look"]);
    has_not(&dom, &["workspace-port25-pick-linode", "workspace-port25-filed"]);
}

#[test]
fn a_shut_port_offers_the_list_of_providers_and_then_the_ticket_of_the_one_picked() {
    let _words = crate::l10n::in_english();
    let mut m = manager(window_saying(Port25Sample::Shut));
    press(&mut m.ws, Port25Act::Probe);
    let dom = card_dom(&m);
    for row in unblock::TABLE.iter() {
        has(&dom, &[&format!("workspace-port25-pick-{}", row.id)]);
    }
    has_not(&dom, &["workspace-port25-ticket", "workspace-port25-filed"]);
    // Linode asks for a name: the page says so instead of showing a ticket
    pick(&mut m.ws, "linode");
    let dom = card_dom(&m);
    has(&dom, &["workspace-port25-provider", "workspace-port25-pick-hetzner", "workspace-port25-purpose", "workspace-port25-contact", "workspace-port25-volume", "workspace-port25-ticket-missing", "workspace-port25-filed"]);
    has_not(&dom, &["workspace-port25-send", "workspace-port25-copy"]);
    m.ws.drafts.mail.set(MailField::ContactName, "Ada Lovelace");
    let dom = card_dom(&m);
    has(&dom, &["workspace-port25-support", "workspace-port25-subject", "workspace-port25-ticket", "workspace-port25-copy", "workspace-port25-send", "workspace-port25-filed"]);
    has_not(&dom, &["workspace-port25-ticket-missing"]);
}

#[test]
fn a_provider_without_a_ticket_call_has_no_send_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager(window_saying(Port25Sample::Shut));
    press(&mut m.ws, Port25Act::Probe);
    pick(&mut m.ws, "hetzner");
    let dom = card_dom(&m);
    has_not(&dom, &["workspace-port25-send"]);
    has(&dom, &["workspace-port25-support"]);
}

#[test]
fn an_open_port_has_no_help_and_a_server_without_a_key_has_no_card_body() {
    let _words = crate::l10n::in_english();
    let mut open = manager(window_saying(Port25Sample::Open));
    press(&mut open.ws, Port25Act::Probe);
    pick(&mut open.ws, "linode");
    has_not(&card_dom(&open), &["workspace-port25-provider", "workspace-port25-filed", "workspace-port25-pick-linode"]);
    let mut bare = window();
    bare.workspace.servers[0].key = None;
    let dom = card_dom(&manager(bare));
    has(&dom, &["workspace-port25", "workspace-port25-status"]);
    has_not(&dom, &["workspace-port25-filed", "workspace-port25-pick-linode"]);
}

#[test]
fn after_i_filed_it_the_card_waits_and_offers_to_take_it_back() {
    let _words = crate::l10n::in_english();
    let mut ws = linode_window();
    press(&mut ws, Port25Act::Filed);
    let dom = card_dom(&manager(ws));
    has(&dom, &["workspace-port25-waiting", "workspace-port25-not-filed"]);
    has_not(&dom, &["workspace-port25-filed"]);
}

#[test]
fn the_sheet_shows_the_key_form_the_preview_the_answer_or_the_failure() {
    let _words = crate::l10n::in_english();
    let mut ws = linode_window();
    press(&mut ws, Port25Act::OpenTicket);
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-ticket-token", "workspace-ticket-key-save", "workspace-ticket-scope", "workspace-ticket-close"]);
    has_not(&dom, &["workspace-ticket-send"]);
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    press(&mut ws, Port25Act::OpenTicket);
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-ticket-url", "workspace-ticket-subject", "workspace-ticket-text", "workspace-ticket-key-source", "workspace-ticket-send", "workspace-ticket-other-key", "workspace-ticket-forget-key", "workspace-ticket-close"]);
    has_not(&dom, &["workspace-ticket-token", "workspace-ticket-again"]);
    press(&mut ws, Port25Act::Send);
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-ticket-done", "workspace-ticket-close"]);
    has_not(&dom, &["workspace-ticket-send"]);
    // opened again after a send: the sheet warns before it sends another
    press(&mut ws, Port25Act::CloseTicket);
    press(&mut ws, Port25Act::OpenTicket);
    has(&sheet_dom(&ws), &["workspace-ticket-again", "workspace-ticket-send"]);
    ws.mail_ui.port25.step = Step::Failed(Words::new("azworkspace-port25-send-lost").arg("provider", "Linode"));
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-ticket-failed", "workspace-ticket-close"]);
    has_not(&dom, &["workspace-ticket-send"]);
}

#[test]
fn the_sheet_of_ovhcloud_has_the_three_values_and_a_region() {
    let _words = crate::l10n::in_english();
    let mut ws = window_saying(Port25Sample::Shut);
    pick(&mut ws, "ovhcloud");
    press(&mut ws, Port25Act::OpenTicket);
    has(&sheet_dom(&ws), &["workspace-ticket-ovh-app", "workspace-ticket-ovh-secret", "workspace-ticket-ovh-consumer", "workspace-ticket-ovh-region", "workspace-ticket-key-save"]);
}

#[test]
fn the_sheet_without_a_snapshot_only_closes() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-ticket-close"]);
    has_not(&dom, &["workspace-ticket-send", "workspace-ticket-token"]);
}

#[test]
fn the_state_op_shows_the_step_the_key_and_the_verdict_and_no_secret() {
    let mut ws = linode_window();
    ws.services.keyring.set("azworkspace/ticket-key/linode", "ticket-token-BBBB2222").expect("set");
    press(&mut ws, Port25Act::OpenTicket);
    let before = state_json(&ws);
    assert_eq!((before["step"].as_str(), before["key"].as_str()), (Some("ready"), Some("ticket")));
    press(&mut ws, Port25Act::Send);
    let state = state_json(&ws);
    assert_eq!(state["shown"], "shut");
    assert_eq!(state["provider"], "linode");
    assert_eq!(state["filed"], true);
    assert_eq!(state["sent"], SAMPLE_TICKET);
    assert_eq!(state["key"], "ticket");
    assert_eq!(state["step"], "sent");
    assert!(!state.to_string().contains("ticket-token-BBBB2222"));
}

#[cfg(unix)]
#[test]
fn the_port25_note_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_port25_note_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let path = base.join("state").join("port25.json");
            run(Job::Keep { path: path.clone(), text: "{}".to_string() }, &Limits::default());
            assert_eq!(mode_bits(&path), 0o600, "the note");
            assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
        },
    );
}
