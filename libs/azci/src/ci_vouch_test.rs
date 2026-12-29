use super::*;
use crate::{
    mesh::net::{keys, members, util::Home},
    scratch::Scratch,
};

fn network(name: &str) -> (Scratch, Voucher) {
    let keep = crate::mesh::net::scratch(name);
    let home = Home::at(keep.to_path_buf());
    let _ = members::found(&home, &keys::create_owner(&home).unwrap(), &keys::load_or_create(&home).unwrap(), "box", "home").unwrap();
    (keep, Voucher::At(home))
}

fn signed(voucher: &Voucher, list: &str) -> String {
    match voucher.sign(list).unwrap() {
        Signature::Made(text) => text,
        Signature::NoNetwork => panic!("the machine is in a network"),
    }
}

#[test]
fn a_signature_counts_for_its_own_list_and_from_the_keys_of_the_machine_that_it_names() {
    let (_own, own) = network("vouch-own");
    let (_stranger, stranger) = network("vouch-stranger");
    let mine = signed(&own, "list of run a");
    assert_eq!(own.check("list of run a", Some(&mine)), Ok("box".to_string()));
    assert!(matches!(own.check("list of run b", Some(&mine)), Err(Unvouched::Changed(_))), "the signature of one run lies beside the list of another");

    // act: a stranger signs, and writes the id of the member over their own
    let field = |text: &str, key: &str| serde_json::from_str::<serde_json::Value>(text).unwrap()[key].as_str().unwrap().to_string();
    let theirs = signed(&stranger, "list of run b");
    assert_eq!(own.check("list of run b", Some(&theirs)), Err(Unvouched::Stranger));
    let under_my_name = theirs.replace(&field(&theirs, "signer"), &field(&mine, "signer"));
    assert!(matches!(own.check("list of run b", Some(&under_my_name)), Err(Unvouched::Changed(_))));
    let with_my_keys = under_my_name.replace(&field(&theirs, "keys"), &field(&mine, "keys"));
    assert!(matches!(own.check("list of run b", Some(&with_my_keys)), Err(Unvouched::Changed(_))));
    for text in ["", "{}", "{\"v\":1}", "[]"] {
        assert!(matches!(own.check("list of run a", Some(text)), Err(Unvouched::Changed(_))), "{text:?}");
    }
    assert_eq!(own.check("list of run a", None), Err(Unvouched::NotSigned));
}

#[test]
fn a_machine_in_no_network_signs_nothing_and_takes_nobodys_word() {
    let keep = crate::mesh::net::scratch("vouch-alone");
    let alone = Voucher::At(Home::at(keep.to_path_buf()));
    let (_own, own) = network("vouch-with");
    assert_eq!(alone.sign("list").unwrap(), Signature::NoNetwork);
    assert_eq!(alone.check("list", Some(&signed(&own, "list"))), Err(Unvouched::NoNetwork));
    assert_eq!(std::fs::read_dir(&*keep).unwrap().count(), 0, "no key was made for it");
}
