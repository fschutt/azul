use azworkspace_core::{
    admin_model::Workspace,
    limits::Limits,
    registrar::{Money, Price, Quote, Receipt, Verdict},
    timing::iso_from_unix,
};

use super::*;
use crate::{
    ws::Services,
    ws_e2e::press,
    ws_e2e_buy::{buy_now, confirmation, priced, shown_of, start, world_of},
    ws_buy_fakes::{NAME_EPIK, NAME_FREE, NAME_PREMIUM},
    ws_fakes::SAMPLE_CF_TOKEN,
};

const DAY: i64 = 86_400;

/// A window of a run for users: nothing in it is a sample, so the timer decides by itself.
fn real_window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::real(), None)
}

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, name);
    ws
}

fn price(amount: &str) -> Price {
    Price { currency: "USD".to_string(), registration: Money::parse(amount).expect("a price"), renewal: None }
}

fn quote_of(name: &str, verdict: Verdict, amount: &str) -> Quote {
    Quote { name: name.to_string(), verdict, price: Some(price(amount)) }
}

fn effects(ws: &mut Ws, act: BuyAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

#[test]
fn the_key_that_is_typed_is_never_printed_not_even_in_the_debug_text_of_the_state() {
    let mut drafts = BuyDrafts::default();
    drafts.set(BuyField::Key, "cf-key-0123456789-secret");
    assert_eq!(drafts.get(BuyField::Key), "cf-key-0123456789-secret");
    let text = format!("{drafts:?}");
    assert!(!text.contains("secret") && !text.contains("0123456789"), "{text}");
    assert!(text.contains("***"), "{text}");
    let ui = BuyUi { session: Some((Seller::Epik, Secret::new("epik-key-9876543210-secret"))), ..BuyUi::default() };
    let text = format!("{ui:?}");
    assert!(!text.contains("9876543210") && !text.contains("epik-key"), "{text}");
}

#[test]
fn a_typed_key_is_one_line_with_no_space_and_is_trimmed() {
    assert!(typed_key(String::new()).is_err());
    assert!(typed_key("   ".to_string()).is_err());
    assert!(typed_key("two words".to_string()).is_err());
    assert!(typed_key("line\nbreak".to_string()).is_err());
    assert!(typed_key("a".repeat(MAX_KEY_CHARS + 1)).is_err());
    assert_eq!(typed_key("a".repeat(MAX_KEY_CHARS)).map(|key| key.expose().len()), Ok(MAX_KEY_CHARS));
    let key = typed_key("  abc123  ".to_string()).expect("a key");
    assert_eq!(key.expose(), "abc123");
    let refusal = typed_key("a b".to_string()).expect_err("a key with a space");
    assert_eq!(refusal.key, "azworkspace-buy-key-shape");
}

#[test]
fn saving_a_key_takes_the_text_out_of_the_draft_at_once() {
    let mut ws = window("test-draft");
    ws.drafts.buy.key = SAMPLE_CF_TOKEN.to_string();
    let out = effects(&mut ws, BuyAct::KeySave);
    assert!(ws.drafts.buy.key.is_empty());
    assert_eq!(out.len(), 1);
    // a key that is not one is refused in words and the draft is empty as well
    ws.drafts.buy.key = "no good".to_string();
    let out = effects(&mut ws, BuyAct::KeySave);
    assert!(out.is_empty());
    assert!(ws.drafts.buy.key.is_empty());
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-key-shape"));
}

#[test]
fn only_the_timer_and_the_first_look_leave_the_last_notice_alone() {
    for act in [BuyAct::Load, BuyAct::ReadKeys, BuyAct::Poll, BuyAct::LookExpiry] {
        assert!(act.by_timer(), "{act:?}");
    }
    for act in [BuyAct::KeySave, BuyAct::Review, BuyAct::Cancel, BuyAct::LookAgain, BuyAct::CloseReceipt, BuyAct::Pick("a.com".to_string())] {
        assert!(!act.by_timer(), "{act:?}");
    }
}

#[test]
fn a_look_without_a_purchase_that_waits_sends_nothing() {
    let mut ws = window("test-poll-none");
    assert!(effects(&mut ws, BuyAct::Poll).is_empty());
    assert_eq!(ws.running, 0);
}

#[test]
fn the_button_of_the_confirmation_does_nothing_when_the_sheet_is_not_open() {
    let mut ws = window("test-no-sheet");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    let shown = shown_of(&ws).expect("the confirmation shows a purchase");
    ws.sheet = Sheet::None;
    let out = effects(&mut ws, BuyAct::Buy(shown));
    assert!(out.is_empty());
    assert!(!ws.buy.sending);
    assert_eq!(world_of(&ws).map(|world| world.account().registrar.register_calls().len()), Some(0));
}

#[test]
fn what_the_sheet_showed_must_be_what_the_order_says_or_nothing_is_sent() {
    let mut ws = window("test-mismatch");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    let mut shown = shown_of(&ws).expect("the confirmation shows a purchase");
    shown.price = "1.00".to_string();
    let out = effects(&mut ws, BuyAct::Buy(shown));
    assert!(out.is_empty());
    assert!(!ws.buy.sending);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-mismatch"));
    assert!(matches!(ws.sheet, Sheet::Buy(BuySheet::Confirm)), "the sheet stays: the user may read it again");
    assert_eq!(world_of(&ws).map(|world| world.account().registrar.register_calls().len()), Some(0));
}

#[test]
fn the_button_of_the_confirmation_works_once_a_second_press_sends_nothing() {
    let mut ws = window("test-twice");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    let shown = shown_of(&ws).expect("the confirmation shows a purchase");
    let first = effects(&mut ws, BuyAct::Buy(shown.clone()));
    assert_eq!(first.len(), 1, "one job, and it is the purchase");
    assert!(ws.buy.sending);
    assert!(matches!(ws.sheet, Sheet::None));
    assert!(ws.buy.confirm.is_none());
    let second = effects(&mut ws, BuyAct::Buy(shown));
    assert!(second.is_empty());
}

#[test]
fn a_cancelled_confirmation_leaves_nothing_to_press() {
    let mut ws = window("test-cancel");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    press(&mut ws, Act::Buy(BuyAct::Cancel));
    assert!(ws.buy.confirm.is_none());
    assert!(matches!(ws.sheet, Sheet::None));
    assert_eq!(world_of(&ws).map(|world| world.account().registrar.register_calls().len()), Some(0));
}

#[test]
fn a_premium_name_is_told_as_premium_and_never_opens_a_confirmation() {
    let mut ws = window("test-premium");
    priced(&mut ws, Seller::Cloudflare, NAME_PREMIUM);
    assert!(matches!(ws.buy.quote, Some((_, Quote { verdict: Verdict::Premium, .. }))));
    press(&mut ws, Act::Buy(BuyAct::Review));
    assert!(ws.buy.confirm.is_none());
    assert!(matches!(ws.sheet, Sheet::None));
    assert_eq!(ws.buy.said.as_ref().map(|words| words.key.as_str()), Some("azworkspace-reg-premium-off"));
}

#[test]
fn a_premium_name_at_epik_is_told_that_epik_does_not_sell_it_through_its_interface() {
    let mut ws = window("test-premium-epik");
    if let Some(world) = world_of(&ws) {
        world.epik().epik_offer(azworkspace_testbeds::provider_sims::EpikOffer {
            domain: "grand-name.com".to_string(),
            available: true,
            reason: String::new(),
            premium: true,
            price_cents: 300_000,
            renewal_cents: 300_000,
        });
    }
    priced(&mut ws, Seller::Epik, "grand-name.com");
    press(&mut ws, Act::Buy(BuyAct::Review));
    assert!(ws.buy.confirm.is_none());
    assert_eq!(ws.buy.said.as_ref().map(|words| words.key.as_str()), Some("azworkspace-epik-premium-api"));
}

#[test]
fn while_a_purchase_is_open_no_other_is_reviewed_or_sent() {
    let mut ws = window("test-open");
    crate::ws_e2e::scene(&mut ws, "buy-unknown").expect("a scene");
    assert!(open_words(&ws).is_some());
    ws.buy.quote = Some((Seller::Cloudflare, quote_of("another-name.com", Verdict::CanBuy, "9.00")));
    press(&mut ws, Act::Buy(BuyAct::Review));
    assert!(ws.buy.confirm.is_none());
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-open"));
    // the same name again, from the page: the price is asked and the confirmation still does not open
    priced(&mut ws, Seller::Cloudflare, NAME_FREE);
    press(&mut ws, Act::Buy(BuyAct::Review));
    assert!(ws.buy.confirm.is_none());
    assert!(matches!(ws.sheet, Sheet::None));
}

#[test]
fn a_purchase_that_waits_is_a_reason_not_to_review_another() {
    let mut ws = window("test-waiting");
    crate::ws_e2e::scene(&mut ws, "buy-waiting").expect("a scene");
    assert_eq!(open_words(&ws).map(|words| words.key), Some("azworkspace-buy-open".to_string()));
}

#[test]
fn the_timer_asks_for_the_journals_first_then_looks_every_few_seconds_and_never_in_a_sample() {
    let mut ws = real_window();
    assert_eq!(due(&ws, 1_000_000), None, "the start reads no keys: the timer waits until the person opened the gate");
    ws.services.gate.open("a test: the person acted");
    assert_eq!(due(&ws, 1_000_000), Some(BuyAct::Load));
    ws.buy.loaded = true;
    ws.buy.keys_read = true;
    ws.buy.expiry_at = 1_000_000;
    assert_eq!(due(&ws, 1_000_000), None);
    ws.buy.following = Some(Following { seller: Seller::Cloudflare, name: NAME_FREE.to_string(), since: 999_990, last_poll: 999_998, misses: 0 });
    assert_eq!(due(&ws, 1_000_000), None, "not yet: a look every few seconds, not at every tick");
    let wait = i64::try_from(POLL_EVERY_SECS).unwrap_or(0);
    assert_eq!(due(&ws, u64::try_from(999_998 + wait).unwrap_or(0)), Some(BuyAct::Poll));
    ws.buy.sending = true;
    assert_eq!(due(&ws, 2_000_000), None, "while an order is sent nothing is looked at");
    ws.buy.sending = false;
    ws.running = 1;
    assert_eq!(due(&ws, 2_000_000), None, "one thing at a time");
    let mut sample = window("test-due-sample");
    sample.buy.loaded = false;
    assert_eq!(due(&sample, 2_000_000), None);
}

#[test]
fn the_timer_asks_for_the_keys_only_when_the_cards_are_on_the_page_and_for_the_expiry_twice_a_day() {
    let mut ws = real_window();
    ws.services.gate.open("a test: the person acted");
    ws.buy.loaded = true;
    ws.buy.expiry_at = 1_000_000;
    assert_eq!(due(&ws, 1_000_100), None);
    ws.open_section(crate::ws_nav::Section::Domains);
    assert_eq!(due(&ws, 1_000_100), Some(BuyAct::ReadKeys));
    ws.buy.keys_read = true;
    assert_eq!(due(&ws, 1_000_100), None, "no domain, no expiry to ask for");
    let limits = ws.limits.clone();
    assert!(ws.workspace.add_domain("my-pages.net", &limits).is_ok());
    assert_eq!(due(&ws, 1_000_100), None);
    assert_eq!(due(&ws, 1_000_000 + u64::try_from(EXPIRY_EVERY_SECS).unwrap_or(0)), Some(BuyAct::LookExpiry));
}

#[test]
fn the_expiry_lines_are_yellow_at_sixty_days_red_at_fourteen_and_red_after() {
    let now = 1_800_000_000;
    let line = |days: i64, seconds: i64| {
        let found = Expiry { name: "my-pages.net".to_string(), expires: iso_from_unix(now + days * DAY + seconds), seller: Some("Cloudflare".to_string()) };
        expiry_line(&found, now)
    };
    assert!(line(EXPIRY_YELLOW_DAYS + 1, 0).is_none());
    let (level, words) = line(EXPIRY_YELLOW_DAYS, 0).expect("yellow");
    assert_eq!((level, words.key.as_str()), (Level::Warn, "azworkspace-buy-expires-yellow"));
    let (level, words) = line(EXPIRY_RED_DAYS + 1, 0).expect("yellow");
    assert_eq!((level, words.key.as_str()), (Level::Warn, "azworkspace-buy-expires-yellow"));
    let (level, words) = line(EXPIRY_RED_DAYS, 0).expect("red");
    assert_eq!((level, words.key.as_str()), (Level::Fail, "azworkspace-buy-expires-red"));
    let (level, words) = line(0, 3_600).expect("red");
    assert_eq!((level, words.key.as_str()), (Level::Fail, "azworkspace-buy-expires-red"));
    let (level, words) = line(0, -3_600).expect("expired");
    assert_eq!((level, words.key.as_str()), (Level::Fail, "azworkspace-buy-expired"));
    let (level, words) = line(-30, 0).expect("expired");
    assert_eq!((level, words.key.as_str()), (Level::Fail, "azworkspace-buy-expired"));
    // what the words are given to say
    let (_, words) = line(9, 0).expect("red");
    assert!(words.args.contains(&("name".to_string(), "my-pages.net".to_string())));
    assert!(words.args.contains(&("seller".to_string(), "Cloudflare".to_string())));
    assert!(words.args.iter().any(|(key, value)| key == "days" && value == "9"));
    // a text that is no date says nothing
    let found = Expiry { name: "my-pages.net".to_string(), expires: "soon".to_string(), seller: None };
    assert!(expiry_line(&found, now).is_none());
}

#[test]
fn a_registry_that_does_not_name_the_seller_is_told_as_your_registrar() {
    let _words = crate::l10n::in_english();
    let now = 1_800_000_000;
    let found = Expiry { name: "my-pages.net".to_string(), expires: iso_from_unix(now + 5 * DAY), seller: None };
    let (_, words) = expiry_line(&found, now).expect("red");
    assert!(words.args.contains(&("seller".to_string(), "your registrar".to_string())), "{:?}", words.args);
}

#[test]
fn the_expiry_of_a_receipt_stands_in_for_a_registry_that_does_not_say() {
    let _words = crate::l10n::in_english();
    let mut ws = window("test-expiry-receipt");
    let limits = ws.limits.clone();
    assert!(ws.workspace.add_domain("fresh-start.com", &limits).is_ok());
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
    ws.buy.books[Seller::Cloudflare.index()].receipts.push(Receipt {
        name: "fresh-start.com".to_string(),
        price: Money::parse("10.46").expect("a price"),
        currency: "USD".to_string(),
        years: 1,
        bought_at: now,
        created_at: Some(iso_from_unix(now)),
        expires_at: Some(iso_from_unix(now + 10 * DAY)),
        intent: 1,
    });
    let found = expiries(&ws);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].seller.as_deref(), Some("Cloudflare"));
    let (level, _) = expiry_of(&ws, "fresh-start.com").expect("a line for a name that runs out in ten days");
    assert_eq!(level, Level::Fail);
    assert!(expiry_of(&ws, "example.org").is_none());
    // the registry's answer for the same name wins
    ws.buy.expiry.push(Expiry { name: "fresh-start.com".to_string(), expires: iso_from_unix(now + 200 * DAY), seller: None });
    assert!(expiry_of(&ws, "fresh-start.com").is_none());
}

#[test]
fn only_names_of_the_workspace_get_a_line_about_their_expiry() {
    let mut ws = window("test-expiry-names");
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
    ws.buy.expiry.push(Expiry { name: "not-mine.com".to_string(), expires: iso_from_unix(now + 3 * DAY), seller: None });
    assert!(expiries(&ws).is_empty());
    assert!(lines(&ws).is_empty());
}

#[test]
fn a_receipt_name_goes_into_the_workspace_and_a_name_that_is_not_a_receipt_does_not() {
    let mut ws = window("test-use-name");
    crate::ws_e2e::scene(&mut ws, "buy-receipt").expect("a scene");
    let before = ws.workspace.domains.len();
    press(&mut ws, Act::Buy(BuyAct::UseName("someone-elses.com".to_string())));
    assert_eq!(ws.workspace.domains.len(), before);
    press(&mut ws, Act::Buy(BuyAct::UseName(NAME_FREE.to_string())));
    assert!(ws.workspace.domain(NAME_FREE).is_some());
    assert!(ws.buy.receipt.is_none());
}

#[test]
fn closing_a_receipt_puts_it_away_and_keeps_it_in_the_journal() {
    let mut ws = window("test-close-receipt");
    crate::ws_e2e::scene(&mut ws, "buy-receipt").expect("a scene");
    assert!(ws.buy.receipt.is_some());
    press(&mut ws, Act::Buy(BuyAct::CloseReceipt));
    assert!(ws.buy.receipt.is_none());
    press(&mut ws, Act::Buy(BuyAct::Load));
    assert_eq!(ws.buy.receipts().len(), 1);
}

#[test]
fn the_page_of_the_seller_opens_in_the_browser_and_the_app_pays_nothing() {
    let mut ws = window("test-open-seller");
    for seller in SELLERS {
        let out = effects(&mut ws, BuyAct::OpenSeller(seller));
        assert!(matches!(out.as_slice(), [Effect::OpenUrl(url)] if url == seller.page_url()), "{seller:?}");
        assert!(seller.page_url().starts_with("https://"));
    }
}

#[test]
fn the_buy_key_of_a_seller_is_in_the_key_store_under_a_name_of_its_own_and_not_in_a_file() {
    let mut ws = window("test-key-store");
    priced(&mut ws, Seller::Cloudflare, NAME_FREE);
    assert_eq!(ws.buy.keys[Seller::Cloudflare.index()], KeyState::Kept);
    assert!(ws.drafts.buy.key.is_empty());
    assert!(ws.services.keyring.get(crate::ws_buy_jobs::CLOUDFLARE_ENTRY).ok().flatten().is_some());
}

#[test]
fn a_key_that_can_only_change_dns_is_not_kept() {
    let mut ws = window("test-dns-only");
    crate::ws_e2e::scene(&mut ws, "buy-dns-only").expect("a scene");
    assert_eq!(ws.buy.keys[Seller::Cloudflare.index()], KeyState::DnsOnly);
    assert!(ws.services.keyring.get(crate::ws_buy_jobs::CLOUDFLARE_ENTRY).ok().flatten().is_none());
}

#[test]
fn forgetting_a_key_takes_it_out_of_the_key_store_and_the_price_off_the_page() {
    let mut ws = window("test-forget");
    priced(&mut ws, Seller::Cloudflare, NAME_FREE);
    assert!(ws.buy.quote.is_some());
    press(&mut ws, Act::Buy(BuyAct::KeyForget(Seller::Cloudflare)));
    assert_eq!(ws.buy.keys[Seller::Cloudflare.index()], KeyState::Missing);
    assert!(ws.buy.quote.is_none());
    assert!(ws.services.keyring.get(crate::ws_buy_jobs::CLOUDFLARE_ENTRY).ok().flatten().is_none());
}

#[test]
fn the_purchase_is_in_the_journal_before_the_answer_and_the_receipt_after() {
    let mut ws = window("test-journal");
    crate::ws_e2e::scene(&mut ws, "buy-waiting").expect("a scene");
    let books = &ws.buy.books[Seller::Cloudflare.index()];
    assert_eq!(books.intents.len(), 1);
    assert_eq!(books.intents[0].name, NAME_FREE);
    assert!(books.intents[0].state.open());
    assert!(books.receipts.is_empty());
    for _ in 0..3 {
        press(&mut ws, Act::Buy(BuyAct::Poll));
    }
    let books = &ws.buy.books[Seller::Cloudflare.index()];
    assert_eq!(books.receipts.len(), 1);
    assert!(books.intents.iter().all(|intent| !intent.state.open()));
}

#[test]
fn a_journal_that_was_written_before_a_restart_is_read_and_asked_about_and_nothing_is_bought_again() {
    let mut ws = window("test-restart");
    crate::ws_e2e::scene(&mut ws, "buy-unknown-restart").expect("a scene");
    assert_eq!(ws.buy.open_count(), 1);
    let calls = |ws: &Ws| world_of(ws).map(|world| world.account().registrar.register_calls().len());
    assert_eq!(calls(&ws), Some(0));
    // "look again" asks the seller by name; a GET is all it sends
    press(&mut ws, Act::Buy(BuyAct::LookAgain));
    assert_eq!(calls(&ws), Some(0));
    assert_eq!(ws.buy.open_count(), 1);
    // and a purchase of the same name is not possible while the first one is open
    priced(&mut ws, Seller::Cloudflare, NAME_FREE);
    press(&mut ws, Act::Buy(BuyAct::Review));
    buy_now(&mut ws);
    assert!(ws.buy.confirm.is_none());
    assert_eq!(calls(&ws), Some(0));
}

#[test]
fn only_a_purchase_the_seller_does_not_know_can_be_closed_by_the_user() {
    let mut ws = window("test-dismiss");
    crate::ws_e2e::scene(&mut ws, "buy-waiting").expect("a scene");
    // the seller works on it: closing it would let the user buy the name a second time
    press(&mut ws, Act::Buy(BuyAct::Dismiss(Seller::Cloudflare, NAME_FREE.to_string())));
    assert_eq!(ws.buy.open_count(), 1);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-dismiss-none"));
    crate::ws_e2e::scene(&mut ws, "buy-unknown").expect("a scene");
    press(&mut ws, Act::Buy(BuyAct::Dismiss(Seller::Cloudflare, NAME_FREE.to_string())));
    assert_eq!(ws.buy.open_count(), 0);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-dismissed"));
}

#[test]
fn three_looks_that_cannot_reach_the_seller_stop_the_timer_and_keep_the_purchase_open() {
    let mut ws = window("test-misses");
    crate::ws_e2e::scene(&mut ws, "buy-waiting").expect("a scene");
    let words = Words::new("azworkspace-reg-state-unknown").arg("name", NAME_FREE);
    for round in 1..=3_u8 {
        polled(&mut ws, Seller::Cloudflare, Err(words.clone()));
        assert_eq!(ws.buy.following.is_some(), round < 3, "round {round}");
    }
    assert!(ws.buy.said.is_some());
    assert_eq!(ws.buy.open_count(), 1, "the intent is still open: a look finds it later");
}

#[test]
fn the_look_that_runs_out_of_time_says_so_and_stops_the_timer() {
    let mut ws = window("test-timeout");
    crate::ws_e2e::scene(&mut ws, "buy-waiting").expect("a scene");
    if let Some(following) = ws.buy.following.as_mut() {
        following.since -= i64::try_from(POLL_FOR_SECS).unwrap_or(0) + 1;
    }
    polled(&mut ws, Seller::Cloudflare, Ok(None));
    assert!(ws.buy.following.is_none());
    assert_eq!(ws.buy.said.as_ref().map(|words| words.key.as_str()), Some("azworkspace-reg-poll-timeout"));
}

#[test]
fn a_purchase_at_the_other_seller_is_a_purchase_of_its_own_journal() {
    let mut ws = window("test-epik-journal");
    confirmation(&mut ws, Seller::Epik, NAME_EPIK);
    buy_now(&mut ws);
    assert!(ws.buy.books[Seller::Cloudflare.index()].intents.is_empty());
    assert_eq!(ws.buy.books[Seller::Epik.index()].intents.len(), 1);
    assert_eq!(world_of(&ws).map(|world| world.epik().epik_create_calls().len()), Some(1));
    assert_eq!(world_of(&ws).map(|world| world.account().registrar.register_calls().len()), Some(0));
}

#[test]
fn every_seller_has_its_own_journal_file_and_its_own_page() {
    let files: Vec<&str> = SELLERS.iter().map(|seller| seller.journal_file()).collect();
    assert_eq!(files, vec!["registrar-cloudflare.json", "registrar-epik.json"]);
    assert_eq!(SELLERS.iter().map(|seller| seller.index()).collect::<Vec<_>>(), vec![0, 1]);
    assert_ne!(Seller::Cloudflare.id(), Seller::Epik.id());
}

#[test]
fn the_state_op_names_of_the_flow_are_there() {
    assert_eq!(name(&BuySheet::Confirm), "buy-confirm");
    for state in [KeyState::Unknown, KeyState::Missing, KeyState::Kept, KeyState::DnsOnly] {
        assert!(!state.name().is_empty());
    }
}

#[test]
fn the_limits_are_typed_cut_into_their_range_and_kept_for_the_next_start() {
    let mut ws = window("test-limits");
    crate::ws_e2e_buy::set_limits(&mut ws, "80", "150");
    assert_eq!(ws.buy.settings.per_purchase.to_string(), "80.00");
    assert_eq!(ws.buy.settings.per_day.to_string(), "150.00");
    assert!(!ws.buy.settings.premium, "the switch for premium names is never turned on by the window");
    assert_eq!(ws.drafts.buy.per_purchase, "80.00");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-limits-saved"));
    // the window starts again: what was typed is gone and what was kept is read
    ws.buy = BuyUi::default();
    ws.drafts.buy = BuyDrafts::default();
    press(&mut ws, Act::Buy(BuyAct::Load));
    assert_eq!(ws.buy.settings.per_purchase.to_string(), "80.00");
    assert_eq!(ws.buy.settings.per_day.to_string(), "150.00");
    assert_eq!(ws.drafts.buy.per_day, "150.00", "the fields show the limits in force");
}

#[test]
fn a_limit_outside_the_range_is_cut_and_the_notice_says_what_was_changed() {
    let mut ws = window("test-limits-cut");
    crate::ws_e2e_buy::set_limits(&mut ws, "0", "99999");
    assert_eq!(ws.buy.settings.per_purchase.to_string(), "1.00");
    assert_eq!(ws.buy.settings.per_day.to_string(), "5000.00");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-reg-cap-changed"));
    // the day never allows less than one purchase
    crate::ws_e2e_buy::set_limits(&mut ws, "100", "20");
    assert_eq!(ws.buy.settings.per_purchase.to_string(), "100.00");
    assert_eq!(ws.buy.settings.per_day.to_string(), "100.00");
}

#[test]
fn a_limit_that_is_no_number_is_told_so_and_nothing_is_saved() {
    let mut ws = window("test-limits-shape");
    for (one, day) in [("abc", "100"), ("50", ""), ("-5", "10"), ("1e3", "10")] {
        ws.drafts.buy.per_purchase = one.to_string();
        ws.drafts.buy.per_day = day.to_string();
        let out = effects(&mut ws, BuyAct::LimitsSave);
        assert!(out.is_empty(), "{one:?} {day:?}");
        assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-limit-shape"), "{one:?} {day:?}");
    }
    assert_eq!(ws.buy.settings, BuySettings::default());
}

#[test]
fn the_enter_key_saves_the_key_in_the_key_field_and_the_limits_in_the_limit_fields() {
    assert!(matches!(enter(BuyField::Key), Some(Act::Buy(BuyAct::KeySave))));
    assert!(matches!(enter(BuyField::PerPurchase), Some(Act::Buy(BuyAct::LimitsSave))));
    assert!(matches!(enter(BuyField::PerDay), Some(Act::Buy(BuyAct::LimitsSave))));
}

#[test]
fn a_price_above_the_limit_is_refused_before_anything_is_sent() {
    let mut ws = window("test-over-limit");
    crate::ws_e2e::scene(&mut ws, "buy-over-limit").expect("a scene");
    assert_eq!(ws.buy.said.as_ref().map(|words| words.key.as_str()), Some("azworkspace-reg-over-cap"));
    assert_eq!(world_of(&ws).map(|world| world.account().registrar.register_calls().len()), Some(0));
    assert_eq!(ws.buy.open_count(), 0);
}

#[test]
fn the_name_of_a_registrar_with_a_full_stop_does_not_double_it_at_the_end_of_the_line() {
    let _words = crate::l10n::in_english();
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
    let found = Expiry { name: "example.org".to_string(), expires: iso_from_unix(now + 40 * DAY), seller: Some("NameCheap, Inc.".to_string()) };
    let (_, words) = expiry_line(&found, now).expect("yellow");
    assert_eq!(words.get("seller"), Some("NameCheap, Inc"));
    let nothing = Expiry { seller: Some(" . ".to_string()), ..found };
    let (_, words) = expiry_line(&nothing, now).expect("yellow");
    assert_eq!(words.get("seller"), Some("your registrar"));
}
