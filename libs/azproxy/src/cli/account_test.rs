//! `azproxy acme` on a server and on the computer of the owner.

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    acme,
    acme_change::Had,
    args, help,
    store::served::tests::{bed, B},
};

fn typed(env: &Env, line: &str) -> (Result<i32, Failure>, String) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let parsed = args::parse(help::find("acme").unwrap(), &words).unwrap();
    let mut out = Vec::new();
    let done = super::super::acme_command(&parsed, env, &mut out, &mut Vec::new());
    (done, String::from_utf8(out).unwrap())
}

/// RED when the new key does not take the place of the old one, or when a server that came in later gets none.
#[test]
fn a_server_puts_the_new_key_in_the_place_of_the_old_one() {
    let bed = bed();
    let now = bed.goes_to(B);
    let account = acme::AccountName::of(&"b0".repeat(16), acme::LETS_ENCRYPT).unwrap();
    let (old, new) = (acme::new_key(&mut OsRng).unwrap(), acme::new_key(&mut OsRng).unwrap());
    let pem = acme::key_pem(&new).to_string();
    let env = Env { stdin: Some(crate::cli::Input::new(move |_| Ok(pem.clone().into_bytes()))), ..crate::cli::tests::env(&azul_storage::testing::TempDir::new("azproxy-account")) };
    let root = now.base_root().display().to_string();
    let take = format!("take-account {} --root {root} --json", account.as_str());
    let had = |out: &str| Had::of_word(serde_json::from_str::<serde_json::Value>(out).unwrap()["had"].as_str().unwrap()).unwrap();
    let (done, out) = typed(&env, &take);
    assert_eq!((done.unwrap(), had(&out)), (exit::OK, Had::None));
    assert_eq!(acme_site::thumbprint_of(&now, &account), Some(acme::thumbprint(&new)));
    acme_site::keep_account(&now, &account, &acme::key_pem(&old), &acme::thumbprint(&old)).unwrap();
    let (_, out) = typed(&env, &format!("accounts --root {root} --json"));
    assert!(out.contains(account.as_str()) && out.contains(&acme::thumbprint(&old)), "{out}");
    let (_, out) = typed(&env, &take);
    assert_eq!(had(&out), Had::Key(acme::thumbprint(&old)));
    assert_eq!(std::fs::read_to_string(now.acme_thumbprint_file(&account)).unwrap().trim(), acme::thumbprint(&new));
    std::fs::write(now.acme_account_file(&account), "damaged").unwrap();
    assert_eq!(had(&typed(&env, &take).1), Had::Unread);
    let (_, out) = typed(&env, &format!("take-account ../x --root {root} --json"));
    assert!(out.contains("acme-account"), "the name becomes the name of a file: {out}");
}

/// The server was in A and is in B. RED when it says that it has the account of A, or takes a new key of it: it is outside of that network.
#[test]
fn a_server_has_the_accounts_of_the_network_of_now_only() {
    let bed = bed();
    let account = acme::AccountName::of(&"a0".repeat(16), acme::LETS_ENCRYPT).unwrap();
    let (old, new) = (acme::new_key(&mut OsRng).unwrap(), acme::new_key(&mut OsRng).unwrap());
    let first = bed.now();
    acme_site::keep_account(&first, &account, &acme::key_pem(&old), &acme::thumbprint(&old)).unwrap();
    assert_eq!(acme_site::accounts(&first).unwrap(), [account.clone()]);
    let b = bed.goes_to(B);
    assert_eq!(acme_site::accounts(&b).unwrap(), []);
    assert_eq!(acme_site::change_account(&b, &account, &acme::key_pem(&new)).unwrap_err().code, "acme-network");
    assert_eq!(acme_site::accounts(&b).unwrap(), []);
    assert_eq!(std::fs::read_to_string(first.acme_thumbprint_file(&account)).unwrap().trim(), acme::thumbprint(&old));
}

#[test]
fn the_words_of_the_owner_need_an_account_and_say_when_nothing_is_open() {
    let env = crate::cli::tests::env(&azul_storage::testing::TempDir::new("azproxy-account"));
    let (done, out) = typed(&env, "go-on");
    assert_eq!((done.unwrap(), out.as_str()), (exit::OK, "No change of an ACME account is open\n"));
    assert_eq!(typed(&env, "new-account").0.unwrap_err().exit, exit::USAGE);
    assert_eq!(typed(&env, "take-account account-x-y").0.unwrap_err().exit, exit::USAGE, "only on a server");
}
