use super::*;
use crate::{
    limits::Limits,
    sitemeta::{self, Mode, Options},
};

fn meta(more: &str) -> SiteMeta {
    let text = format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"shop.example.org\"]\nkind = \"static\"\n{more}");
    sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &Limits::default()).unwrap()
}

fn asks(more: &str) -> Asks {
    Asks::from_list(of_meta(&meta(more))).unwrap()
}

fn policy(text: &str) -> String {
    format!("\n[[header]]\nmatch = \"/*\"\nset = {{ Content-Security-Policy = \"{text}\" }}\n")
}

fn outgoing(asks: &Asks) -> Vec<String> {
    asks.of_group(Group::Outgoing).map(|ask| ask.words.join(" ")).collect()
}

#[test]
fn a_page_with_no_policy_asks_for_every_host() {
    let open = asks("");
    assert_eq!(open.of_group(Group::Host).map(|ask| ask.word(0).to_string()).collect::<Vec<_>>(), ["shop.example.org"]);
    assert_eq!(outgoing(&open), ["form *", "load *", "script *"]);
    // a policy for one path leaves the others open
    assert_eq!(outgoing(&asks("\n[[header]]\nmatch = \"/a/*\"\nset = { Content-Security-Policy = \"default-src 'none'; form-action 'none'\" }\n")), ["form *", "load *", "script *"]);
}

#[test]
fn a_policy_names_the_hosts_of_each_use() {
    let closed = asks(&policy("default-src 'self'; form-action 'self'"));
    assert!(outgoing(&closed).is_empty());
    let shop = asks(&policy("default-src 'self' data:; connect-src 'self' https://API.example.net:8443/v1; script-src 'self' 'unsafe-inline' cdn.example.com; form-action https://pay.example.com"));
    assert_eq!(outgoing(&shop), ["form pay.example.com", "load api.example.net:8443", "script cdn.example.com"]);
    // a scheme alone is every host, and it swallows the single ones
    assert_eq!(outgoing(&asks(&policy("default-src 'self'; img-src https:; connect-src api.example.net; form-action 'self'"))), ["load *"]);
    // no form-action: forms may go anywhere, whatever default-src says
    assert_eq!(outgoing(&asks(&policy("default-src 'none'"))), ["form *"]);
}

#[test]
fn the_new_ones_are_what_the_approved_set_does_not_cover() {
    let closed = asks(&policy("default-src 'self'; form-action 'self'"));
    let one = asks(&policy("default-src 'self'; connect-src api.example.net; form-action 'self'"));
    let open = asks("");
    let new: Vec<String> = one.new_over(&closed).into_iter().map(ToString::to_string).collect();
    assert_eq!(new, ["outgoing load api.example.net"]);
    assert!(closed.new_over(&one).is_empty(), "asking for less is not new");
    assert!(one.new_over(&open).is_empty(), "every host covers one host");
    assert_eq!(open.new_over(&one).len(), 3);
    // load does not cover script
    let load_any = asks(&policy("default-src *; script-src 'self'; form-action 'self'"));
    let script = asks(&policy("default-src 'self'; script-src cdn.example.com; form-action 'self'"));
    assert_eq!(script.new_over(&load_any).len(), 1);
}

#[test]
fn an_app_asks_for_its_program_its_secrets_its_storage_and_its_database() {
    let run = |memory: u64, quota: u64| {
        format!(
            "\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\", \"-t\", \"/app\"]\nport = \"auto\"\nworkdir = \"/app\"\nnetwork = \"loopback\"\nsecrets = [\"WP_SECRET\"]\nlimits = {{ memory_mb = {memory} }}\nmount = [{{ guest = \"/app\", from = \"tree\" }}, {{ guest = \"/data/db\", persist = \"db\", quota_mb = {quota} }}]\n\n[run.env]\nWP_SECRET = \"${{secret:WP_SECRET}}\"\n\n[relay]\nalias = \"main\"\nmode = \"handles\"\n",
            "a".repeat(64)
        )
    };
    let text = |memory, quota| format!("format = 2\n\n[site]\nname = \"Blog\"\nhosts = [\"blog.example.org\"]\nkind = \"wasix\"\n{}", run(memory, quota));
    let read = |text: String| Asks::from_list(of_meta(&sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &Limits::default()).unwrap())).unwrap();
    let small = read(text(256, 100));
    assert_eq!(small.of_group(Group::Secret).map(|ask| ask.word(0).to_string()).collect::<Vec<_>>(), ["DB_URL", "WP_SECRET"]);
    assert_eq!(small.of_group(Group::Database).filter(|ask| ask.amount.is_none()).map(|ask| ask.words.join(" ")).collect::<Vec<_>>(), ["main handles", "main write"]);
    assert_eq!(small.of_group(Group::Storage).map(ToString::to_string).collect::<Vec<_>>(), ["storage server db /data/db 100"]);
    assert!(small.of_group(Group::App).any(|ask| ask.word(0) == "program" && ask.word(1) == "php" && ask.word(2) == "8.3.2102"));
    // more memory and more room are new, less is not
    let large = read(text(512, 200));
    assert_eq!(large.new_over(&small).len(), 2);
    assert!(small.new_over(&large).is_empty());
    // so is a larger share of the database, and more of the app at once
    let more = |from: &str, to: &str| {
        let changed = text(256, 100).replace(from, to);
        assert_ne!(changed, text(256, 100));
        read(changed).new_over(&small).into_iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(more("mode = \"handles\"\n", "mode = \"handles\"\nrow_cap = 100000\n"), ["database main rows 100000"]);
    assert_eq!(more("memory_mb = 256", "memory_mb = 256, concurrency = 8"), ["app concurrency 8"]);
    assert!(more("mode = \"handles\"\n", "mode = \"handles\"\nrow_cap = 10\n").is_empty());
}

#[test]
fn a_redirect_a_secret_file_and_an_open_answer_are_said() {
    let page = asks("\n[package]\nallow = [\"/.env.example\"]\n\n[[redirect]]\nfrom = \"/old\"\nto = \"https://other.example.net/new?x=1\"\n\n[[header]]\nmatch = \"/api/*\"\nset = { Access-Control-Allow-Origin = \"*\" }\n");
    assert!(outgoing(&page).contains(&"redirect other.example.net".to_string()));
    assert_eq!(page.of_group(Group::Exposed).map(|ask| ask.words.join(" ")).collect::<Vec<_>>(), ["read-by *", "secret-file /.env.example"]);
}

const STATEMENTS: &str = "format = \"azl-statement-manifest\"\nversion = 1\nhash = \"sha-384\"\n\n[[stmt]]\nhandle = \"0a1b2c3d4e5f\"\nname = \"order_by_id\"\nalias = \"main\"\nkind = \"read\"\nparams = 1\nbind = { 1 = \"check:user.id\" }\norigin = \"rewrite a.php:3\"\n";

#[test]
fn statements_are_read_with_what_they_bind_and_a_list_that_is_none_is_refused() {
    let list = statements(STATEMENTS).unwrap();
    assert_eq!(list.iter().map(ToString::to_string).collect::<Vec<_>>(), ["statement main read order_by_id 1 check:user.id 0a1b2c3d4e5f"]);
    // the same statement without its bind is a new ask
    let loose = Asks::from_list(statements(&STATEMENTS.replace("bind = { 1 = \"check:user.id\" }\n", "")).unwrap()).unwrap();
    assert_eq!(loose.new_over(&Asks::from_list(list).unwrap()).len(), 1);
    for bad in ["", "format = \"other\"\n", &STATEMENTS.replace("0a1b2c3d4e5f", ""), &STATEMENTS.replace("0a1b2c3d4e5f", "a b"), &STATEMENTS.replace("\"read\"", "\"drop\""), &STATEMENTS.replace("kind = \"read\"\n", ""), "format = \"azl-statement-manifest\"\nstmt = 3\n"] {
        assert!(statements(bad).is_err(), "{bad:?}");
    }
    assert!(statements("format = \"azl-statement-manifest\"\nversion = 1\n").unwrap().is_empty());
}

#[test]
fn a_text_that_hides_something_is_written_out_and_a_long_one_keeps_its_difference() {
    assert_eq!(shown("shop\u{202e}gpj.exe\n"), "shop\\u{202e}gpj.exe\\u{a}");
    assert_eq!(shown("a\\u{a}"), "a\\u{5c}u{a}", "a written-out character is not a real one");
    let long = "x".repeat(MAX_WORD_CHARS);
    let (a, b) = (shown(&format!("{long}a")), shown(&format!("{long}b")));
    assert!(a != b && a.len() < MAX_WORD_CHARS + 48, "{a}");
    assert_eq!(shown(&long), long);
}

#[test]
fn the_text_form_reads_back_and_nothing_else_does() {
    let page = asks(&policy("default-src 'self'; connect-src api.example.net; form-action 'self'"));
    let text = page.to_text();
    assert_eq!(Asks::from_text(&text).unwrap(), page);
    for bad in ["", "azlin-asks 2\n", &text.replace("host\t-", "hosts\t-"), &format!("{text}host\t-\taaa\n"), &text.replace("host\t-\t", "host\t07\t")] {
        assert!(Asks::from_text(bad).is_err(), "{bad:?}");
    }
    let many: Vec<Ask> = (0..=MAX_ASKS).map(|n| Ask::new(Group::Host, &[&n.to_string()], None)).collect();
    assert_eq!(Asks::from_list(many).unwrap_err().code, "sdt-asks-many");
}

#[test]
fn the_wanted_sign_in_is_an_ask_and_a_word_that_is_no_mode_is_refused() {
    let words = |more: &str| asks(more).of_group(Group::SignIn).map(|ask| ask.word(0).to_string()).collect::<Vec<_>>();
    assert!(words("").is_empty());
    for mode in crate::sitemeta_visitors::SIGN_IN {
        assert_eq!(words(&format!("\n[visitors]\nsign_in = \"{mode}\"\n")), [mode]);
    }
    let open = asks("\n[visitors]\nsign_in = \"anonymous\"\n");
    assert_eq!(open.new_over(&asks("\n[visitors]\nsign_in = \"team\"\n")).len(), 1, "from the team to everybody asks again");
    for bad in ["\n[visitors]\nsign_in = \"nobody\"\n", "\n[visitors]\n", "\n[visitors]\nsign_in = \"team\"\nmore = 1\n"] {
        let text = format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"shop.example.org\"]\nkind = \"static\"\n{bad}");
        assert!(sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &Limits::default()).is_err(), "{bad}");
    }
}
