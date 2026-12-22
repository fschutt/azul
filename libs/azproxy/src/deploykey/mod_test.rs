use azul_crypto::rng::OsRng;

use super::*;

const HOST: &str = "shop.example.org";

#[test]
fn a_key_is_one_line_with_its_site_and_is_read_back() {
    let secret = Secret::generate(HOST, &mut OsRng).unwrap();
    let text = secret.to_text();
    assert!(text.starts_with("azlin-deploy-1:shop.example.org:3:") && !text.contains('\n'), "a scanner finds it by its first word");
    let read = Secret::from_text(&format!("  {}\r\n", *text)).unwrap();
    assert_eq!((read.site.as_str(), read.id().unwrap()), (HOST, secret.id().unwrap()));
    assert_eq!(read.keys().unwrap().publisher(), secret.id().unwrap(), "a package of the key is signed by the id that the list names");
    assert_ne!(Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap(), secret.id().unwrap());
}

#[test]
fn text_that_is_no_key_is_refused_and_is_in_no_message() {
    let secret = Secret::generate(HOST, &mut OsRng).unwrap();
    let text = secret.to_text().to_string();
    let seed = text.rsplit(':').next().unwrap().to_string();
    for bad in ["", "hello", &text[..text.len() - 2], &text.replace(":3:", ":1:"), &text.replace("azlin-deploy-1", "azlin-deploy-2"), &text.replace(HOST, "../etc"), &format!("{text}:x")] {
        let refusal = Secret::from_text(bad).unwrap_err();
        assert!(!refusal.text.contains(&seed[..16]), "{bad}: {}", refusal.text);
    }
    assert_eq!(format!("{secret:?}"), "Secret(shop.example.org)");
}
