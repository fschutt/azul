use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    path::Path,
};

use super::*;

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

const STATUS: &str = r#"{"currency":"USD","month":"2026-12","balance_micros":17420000,"held_micros":300000,"available_micros":17120000,
 "account":{"monthly_micros":5000000,"on":true,"used_micros":3180000},
 "projects":[{"name":"azul","monthly_micros":5000000,"on":true,"used_micros":2900000},{"name":"site","monthly_micros":2000000,"on":false,"used_micros":280000}],
 "storage_writable":true,
 "last_runs":[{"job":"abc-defg-hij","project":"azul","cost_micros":12300,"day":"2026-12-19"}]}"#;

#[derive(Debug, Clone)]
struct Sent {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

#[derive(Default)]
struct Fake {
    replies: RefCell<VecDeque<(u16, String)>>,
    sent: RefCell<Vec<Sent>>,
}

impl Fake {
    fn with(replies: &[(u16, &str)]) -> Fake {
        Fake { replies: RefCell::new(replies.iter().map(|(c, b)| (*c, b.to_string())).collect()), ..Fake::default() }
    }
}

impl Http for Fake {
    fn call(&self, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
        self.sent.borrow_mut().push(Sent {
            method: method.into(),
            url: url.into(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            body: body.map(|b| String::from_utf8_lossy(b).into_owned()),
        });
        let (code, text) = self.replies.borrow_mut().pop_front().ok_or("the fake has no more answers")?;
        Ok((code, text.into_bytes()))
    }
}

struct Key;

impl Signer for Key {
    fn device(&self) -> String {
        "d1".into()
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        Ok(message.iter().take(2).copied().collect())
    }
}

struct Run {
    code: Result<u8, String>,
    lines: Vec<String>,
    asked: Vec<String>,
    slept: u32,
}

fn run_with(line: &str, http: &Fake, agent: bool, answer: Option<bool>) -> Run {
    let args = match parse(&words(line)) {
        Ok(a) => a,
        Err(e) => return Run { code: Err(e), lines: vec![], asked: vec![], slept: 0 },
    };
    let clock = Cell::new(1_000u64);
    let slept = Cell::new(0u32);
    let now_s = || clock.get();
    let sleep = |d: Duration| {
        slept.set(slept.get() + 1);
        clock.set(clock.get() + d.as_secs());
    };
    let mut asked = Vec::new();
    let mut lines = Vec::new();
    let mut confirm = |q: &str| {
        asked.push(q.to_string());
        answer
    };
    let mut say = |l: &str| lines.push(l.to_string());
    let mut ctx = Ctx {
        http,
        signer: Some(&Key),
        account: "net1".into(),
        base: "http://127.0.0.1:9/".into(),
        agent,
        now_s: &now_s,
        sleep: &sleep,
        confirm: &mut confirm,
        say: &mut say,
    };
    let code = run(&args, &mut ctx);
    Run { code, lines, asked, slept: slept.get() }
}

#[test]
fn the_forms_of_the_command_parse() {
    let p = |l: &str| parse(&words(l));
    assert_eq!(p("").map(|a| a.verb), Ok(Verb::Show));
    assert_eq!(p("topup 20 --method usdc").map(|a| a.verb), Ok(Verb::Topup { amount: Micros(20_000_000), method: Some("usdc".into()) }));
    assert_eq!(p("limit 7.5 --project azul").map(|a| (a.verb, a.project)), Ok((Verb::Limit { amount: Some(Micros(7_500_000)), off: false }, Some("azul".into()))));
    assert_eq!(p("limit --off").map(|a| a.verb), Ok(Verb::Limit { amount: None, off: true }));
    assert_eq!(p("redeem AZK2-abc").map(|a| a.verb), Ok(Verb::Redeem { code: "AZK2-abc".into() }));
    assert_eq!(p("--wait 2m topup 5").map(|a| a.wait_s), Ok(120));
    for bad in ["topup", "topup 0.5", "limit 5 --off", "limit", "show --method card", "redeem", "topup x", "--bogus", "limit 2000000"] {
        assert!(p(bad).is_err(), "{bad}");
    }
}

#[test]
fn amounts_take_up_to_six_decimals() {
    assert_eq!(parse_amount("20"), Ok(Micros(20_000_000)));
    assert_eq!(parse_amount("0.25"), Ok(Micros(250_000)));
    assert_eq!(parse_amount("1.000001"), Ok(Micros(1_000_001)));
    for bad in ["", ".5", "1.0000001", "-1", "1e3", "1,5", "9999999999999"] {
        assert!(parse_amount(bad).is_err(), "{bad}");
    }
}

#[test]
fn show_prints_the_balance_the_limits_and_the_last_run() {
    let fake = Fake::with(&[(200, STATUS)]);
    let r = run_with("", &fake, false, None);
    assert_eq!(r.code, Ok(0));
    assert_eq!(
        r.lines,
        vec![
            "Balance 17.42 USD, held 0.30, available 17.12",
            "December: 3.18 of 5.00 USD (account)",
            "December: 2.90 of 5.00 USD (project azul)",
            "December: 0.28 USD (project site, limit off)",
            "2026-12-19 job abc-defg-hij (azul): cost 0.0123 USD",
        ]
    );
    let sent = fake.sent.borrow();
    assert_eq!((sent[0].method.as_str(), sent[0].url.as_str()), ("GET", "http://127.0.0.1:9/v1/credits/status?account=net1"));
    assert!(sent[0].headers.iter().any(|(k, v)| k == DEVICE_HEADER && v == "d1"));
}

#[test]
fn show_with_a_project_lists_that_project_only() {
    let fake = Fake::with(&[(200, STATUS)]);
    let r = run_with("--project site", &fake, false, None);
    assert_eq!(r.lines.len(), 3);
    assert!(r.lines[2].contains("project site"));
}

#[test]
fn show_json_prints_the_status_document() {
    let fake = Fake::with(&[(200, STATUS)]);
    let r = run_with("--json", &fake, false, None);
    let back: CreditsStatus = serde_json::from_str(&r.lines[0]).expect("json");
    assert_eq!(back.balance_micros, 17_420_000);
}

#[test]
fn an_agent_gets_the_owner_refusal_before_any_change() {
    let fake = Fake::with(&[(200, STATUS)]);
    let r = run_with("limit 20 --project azul", &fake, true, None);
    assert_eq!(r.code, Ok(2));
    assert_eq!(r.lines, vec!["Limit unchanged: only an owner device raises the limit of the project azul or switches it off."]);
    assert_eq!(fake.sent.borrow().len(), 1, "one read, no write");
    let r = run_with("limit --off", &Fake::with(&[(200, STATUS)]), true, None);
    assert_eq!(r.code, Ok(2));
}

#[test]
fn an_agent_may_lower_a_limit() {
    let fake = Fake::with(&[(200, STATUS), (200, STATUS)]);
    let r = run_with("limit 2 --project azul", &fake, true, None);
    assert_eq!(r.code, Ok(0));
    assert!(r.asked.is_empty());
    let sent = fake.sent.borrow();
    assert_eq!(sent[1].method, "POST");
    assert_eq!(sent[1].body.as_deref(), Some(r#"{"account":"net1","project":"azul","monthly_micros":2000000,"on":true}"#));
}

#[test]
fn a_person_confirms_a_raise_and_the_request_is_signed() {
    let fake = Fake::with(&[(200, STATUS), (200, STATUS)]);
    let r = run_with("limit 20", &fake, false, Some(true));
    assert_eq!(r.code, Ok(0));
    assert_eq!(r.asked, vec!["Raise the limit of the account from 5.00 USD to 20.00 USD? Type yes:"]);
    let sent = fake.sent.borrow();
    let h = |name: &str| sent[1].headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    assert_eq!(h(DEVICE_HEADER).as_deref(), Some("d1"));
    assert_eq!(h(TIME_HEADER).as_deref(), Some("1000"));
    // The fake key signs the first two bytes of the message: "PO".
    assert_eq!(h(SIGNATURE_HEADER).as_deref(), Some("504f"));
    assert_eq!(r.lines[0], "December: 3.18 of 5.00 USD (account)");
}

#[test]
fn a_raise_without_a_terminal_needs_yes() {
    let r = run_with("limit 20", &Fake::with(&[(200, STATUS)]), false, None);
    assert!(r.code.is_err());
    let r = run_with("limit 20 --yes", &Fake::with(&[(200, STATUS), (200, STATUS)]), false, None);
    assert_eq!(r.code, Ok(0));
    let r = run_with("limit 20", &Fake::with(&[(200, STATUS)]), false, Some(false));
    assert_eq!((r.code, r.lines), (Ok(2), vec!["Limit unchanged.".to_string()]));
}

#[test]
fn a_top_up_waits_for_the_payment_and_redeems_it() {
    let open = r#"{"id":"t1","url":"https://checkout.example/pay/t1","state":"open"}"#;
    let paid = r#"{"id":"t1","url":"https://checkout.example/pay/t1","state":"paid","code":"AZK2-xyz"}"#;
    let fake = Fake::with(&[(200, open), (200, open), (200, paid), (200, STATUS)]);
    let r = run_with("topup 20 --method card", &fake, false, None);
    assert_eq!(r.code, Ok(0));
    assert_eq!(r.lines, vec!["Pay in the browser: https://checkout.example/pay/t1", "Balance 17.42 USD, held 0.30, available 17.12"]);
    assert_eq!(r.slept, 2);
    let sent = fake.sent.borrow();
    assert_eq!(sent[0].body.as_deref(), Some(r#"{"account":"net1","amount_micros":20000000,"method":"card"}"#));
    assert!(sent[1].url.ends_with("/v1/credits/topup/t1"));
    assert_eq!(sent[3].body.as_deref(), Some(r#"{"account":"net1","code":"AZK2-xyz"}"#));
}

#[test]
fn a_top_up_still_open_after_the_wait_ends_with_still_running() {
    let open = r#"{"id":"t1","url":"https://checkout.example/pay/t1","state":"open"}"#;
    let fake = Fake::with(&[(200, open), (200, open), (200, open)]);
    let r = run_with("--wait 10s topup 5", &fake, false, None);
    assert_eq!(r.code, Ok(crate::follow::STILL_RUNNING));
    assert_eq!(r.lines.last().map(String::as_str), Some("Top-up t1 still open after 10 s."));
}

#[test]
fn a_payment_page_outside_https_is_refused() {
    let fake = Fake::with(&[(200, r#"{"id":"t1","url":"javascript:alert(1)","state":"open"}"#)]);
    assert!(run_with("topup 5", &fake, false, None).code.is_err());
}

#[test]
fn a_refusal_of_the_server_is_its_message() {
    let fake = Fake::with(&[(402, r#"{"code":"spend_limit","message":"Spend limit reached."}"#)]);
    assert_eq!(run_with("", &fake, false, None).code, Err("Spend limit reached.".to_string()));
    let fake = Fake::with(&[(500, "oops")]);
    assert_eq!(run_with("", &fake, false, None).code, Err("GET /v1/credits/status?account=net1: the server answered 500".to_string()));
}

#[test]
fn storage_read_only_and_owed_show_in_the_lines() {
    let mut s: CreditsStatus = serde_json::from_str(STATUS).expect("status");
    s.storage_writable = false;
    s.owed_micros = 250_000;
    let lines = status_lines(&s, None);
    assert_eq!(lines[0], "Balance 17.42 USD, held 0.30, available 17.12, owed 0.25");
    assert!(lines.iter().any(|l| l == "Storage: read-only until a top-up or the next month"));
}

#[test]
fn the_cost_of_a_charged_run_reads_from_its_job_folder() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("credits-cost-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("dir");
    assert_eq!(cost_text(&dir), None);
    fs::write(dir.join("cost"), "12300 USD\n").expect("write");
    assert_eq!(cost_text(&dir).as_deref(), Some("cost 0.0123 USD"));
    fs::write(dir.join("cost"), "x USD").expect("write");
    assert_eq!(cost_text(&dir), None);
    let _ = fs::remove_dir_all(&dir);
}

/// Posts to the sandbox as a browser or a dev switch would.
fn post(url: &str, body: &str) -> u16 {
    let headers = [("content-type", "application/json".to_string())];
    let call = crate::https::Call { method: "POST", url, headers: &headers, body: Some(body.as_bytes()), seconds: 10, most: 1 << 20, redirects: 0 };
    crate::https::send(&call).map(|r| r.status).unwrap_or(0)
}

#[test]
fn the_whole_command_runs_against_the_sandbox_over_http() {
    // The test is the local test stack: it opts in, so the sandbox also starts in a release-profile build (--profile azci-embedded).
    let running = azul_pay_sandbox::start(azul_pay_sandbox::Config { port: 0, local_test_stack: true, ..Default::default() }).expect("the sandbox starts");
    let base = format!("{}/credits", running.base_url());
    let lines = RefCell::new(Vec::<String>::new());
    let run_line = |line: &str, agent: bool| -> Result<u8, String> {
        let args = parse(&words(line))?;
        let now_s = || crate::clock::now_ms() / 1000;
        // the person pays on the page while the command waits
        let sleep = |_: Duration| {
            let url = lines.borrow().iter().rev().find_map(|l| l.strip_prefix("Pay in the browser: ").map(str::to_string));
            if let Some(url) = url {
                assert_eq!(post(&url, ""), 200);
            }
        };
        let mut confirm = |_: &str| -> Option<bool> { None };
        let mut say = |l: &str| lines.borrow_mut().push(l.to_string());
        let mut ctx = Ctx { http: &Real, signer: Some(&Key), account: "net1".into(), base: base.clone(), agent, now_s: &now_s, sleep: &sleep, confirm: &mut confirm, say: &mut say };
        run(&args, &mut ctx)
    };
    assert_eq!(run_line("topup 20 --method card", false), Ok(0));
    assert!(lines.borrow().last().is_some_and(|l| l.starts_with("Balance 20.00 USD, held 0.00, available 20.00")), "{:?}", lines.borrow());
    // an agent is refused a raise; the owner device raises
    assert_eq!(run_line("limit 20", true), Ok(2));
    assert_eq!(post(&format!("{base}/_dev/owner"), r#"{"device":"d1"}"#), 200);
    assert_eq!(run_line("limit 20 --yes", false), Ok(0));
    // a cloud run is charged, and the status shows its cost
    assert_eq!(post(&format!("{base}/_dev/charge"), r#"{"account":"net1","project":"azul","job":"abc-defg-hij","cost_micros":12300}"#), 200);
    lines.borrow_mut().clear();
    assert_eq!(run_line("", false), Ok(0));
    let shown = lines.borrow().clone();
    assert_eq!(shown[0], "Balance 19.9877 USD, held 0.00, available 19.9877");
    assert!(shown.iter().any(|l| l.ends_with("of 20.00 USD (account)")), "{shown:?}");
    assert!(shown.iter().any(|l| l.ends_with("job abc-defg-hij (azul): cost 0.0123 USD")), "{shown:?}");
    running.stop();
}

#[test]
fn an_agent_cannot_lift_the_limit_by_setting_the_override_to_off() {
    let var = |name: &str| match name {
        "CLAUDECODE" => Some("1".to_string()),
        "AZCI_AGENT" => Some("off".to_string()),
        _ => None,
    };
    assert!(caller_is_agent(&var));
    assert!(!caller_is_agent(&|_: &str| None));
    let fake = Fake::with(&[(200, STATUS), (200, STATUS)]);
    let r = run_with("limit --off --yes", &fake, caller_is_agent(&var), None);
    assert_eq!(r.code, Ok(2));
    assert_eq!(fake.sent.borrow().len(), 1, "only the status was asked for");
}
