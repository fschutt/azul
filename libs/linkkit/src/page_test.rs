use azul_crypto::rng::testing::SeqRng;

use super::*;

const LIST: &str = "https://s3.example.test/my bucket/.azlin/shares/0f.azs?X-Amz-Signature=a%2Fb&x=1#no";
const PAGE: &str = "https://drive.example.test/open/";

fn rng() -> SeqRng {
    SeqRng::counting(1, 4096)
}

#[test]
fn a_link_is_read_back_as_it_was_made() {
    let keys = NewKeys::new(None, &mut rng()).unwrap();
    let text = keys.link(LIST, false).to_text(PAGE).unwrap();
    assert!(text.starts_with("https://drive.example.test/open/#m=https%3A%2F%2Fs3.example.test%2Fmy%20bucket%2F"), "{}", text.as_str());
    assert_eq!(text.matches('#').count(), 1);
    for text in [text.as_str(), text.split_once('#').unwrap().1, &format!("  {}\n", text.as_str())] {
        let read = PageLink::parse(text).unwrap();
        assert_eq!(read.list, LIST);
        assert!(!read.needs_password() && !read.served);
        assert_eq!(*read.list_key(None).unwrap(), *keys.list_key);
        assert!(!format!("{read:?}").contains("s3"), "nothing of a link is in a log");
    }
}

#[test]
fn a_password_is_a_part_of_the_key() {
    let keys = NewKeys::new(Some("apfel baum"), &mut rng()).unwrap();
    let text = keys.link(LIST, false).to_text(PAGE).unwrap();
    assert!(!text.contains("apfel"));
    let read = PageLink::parse(&text).unwrap();
    assert!(read.needs_password());
    assert_eq!(*read.list_key(Some("apfel baum")).unwrap(), *keys.list_key);
    assert_ne!(*read.list_key(Some("apfel baun")).unwrap(), *keys.list_key);
    assert!(read.list_key(None).is_err());
    // Whoever takes the password out of the link has the key of the link, and that opens nothing.
    let without = PageLink::parse(text.split_once("&p=").unwrap().0).unwrap();
    assert_ne!(*without.list_key(None).unwrap(), *keys.list_key);
    assert!(NewKeys::new(Some("1234567"), &mut rng()).is_err());
    assert!(NewKeys::new(Some(&"x".repeat(2000)), &mut rng()).is_err());
}

#[test]
fn a_damaged_link_says_what_is_missing() {
    let key = "ab".repeat(32);
    let salt = "cd".repeat(16);
    for (text, why) in [
        (String::new(), UrlError::NoId),
        ("https://drive.example.test/open/".into(), UrlError::NoId),
        ("#m=https%3A%2F%2Fx".into(), UrlError::NoKey),
        ("#m=https%3A%2F%2Fx&k=".into(), UrlError::NoKey),
        (format!("#k={key}"), UrlError::NoId),
        (format!("#m=&k={key}"), UrlError::NoId),
        (format!("#m=%zz&k={key}"), UrlError::BadBase),
        (format!("#m=%+1&k={key}"), UrlError::BadBase),
        (format!("#m=%ff&k={key}"), UrlError::BadBase),
        (format!("#m=x%2&k={key}"), UrlError::BadBase),
        (format!("#m=x&k={}", &key[2..]), UrlError::BadKey),
        (format!("#m=x&k={}zz", &key[2..]), UrlError::BadKey),
        (format!("#m=x&k={key}&p=1"), UrlError::BadKey),
        (format!("#m=x&k={key}&p={salt}.65536.3"), UrlError::BadKey),
        (format!("#m=x&k={key}&p={salt}.65536.3.4.5"), UrlError::BadKey),
        (format!("#m=x&k={key}&p={salt}.4294967295.3.4"), UrlError::BadKey),
        (format!("#m={}&k={key}", "x".repeat(PAGE_LINK_MAX)), UrlError::TooLong),
    ] {
        assert_eq!(PageLink::parse(&text).unwrap_err(), why, "{}", text.get(..80).unwrap_or(&text));
    }
}

#[test]
fn a_page_has_an_address() {
    let link = NewKeys::new(None, &mut rng()).unwrap().link(LIST, false);
    for page in ["", "https://x/#a", "https://x/\n"] {
        assert_eq!(link.to_text(page).unwrap_err(), UrlError::BadBase, "{page:?}");
    }
}

/// The letter says who is asked: a server that is taken for the list itself would be a damaged link.
#[test]
fn a_link_says_whether_a_server_knows_where_the_list_is() {
    let keys = NewKeys::new(None, &mut rng()).unwrap();
    let text = keys.link("https://token.example.test/l/a.b-c_d", true).to_text(PAGE).unwrap();
    assert!(text.starts_with("https://drive.example.test/open/#l=https%3A%2F%2Ftoken.example.test%2Fl%2Fa.b-c_d&k="), "{}", text.as_str());
    let read = PageLink::parse(&text).unwrap();
    assert_eq!((read.served, read.list.as_str()), (true, "https://token.example.test/l/a.b-c_d"));
    assert_eq!(*read.list_key(None).unwrap(), *keys.list_key);
}
