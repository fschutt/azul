use super::*;

static FORM: &str = "comment=Nice+shop%2C%0D%0A%3Cb%3Ereally%3C%2Fb%3E&author=Ann&email=&comment_post_ID=6&_wpnonce=0a1b";

fn request(headers: &[(&str, &str)], body: &str) -> Request {
    let own = [("Host", "shop.example.org"), ("Origin", "https://shop.example.org"), ("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")];
    let mut all: Vec<(String, String)> = vec![("Content-Length".to_string(), body.len().to_string())];
    // One of the test takes the place of the usual one; an empty one takes it away.
    all.extend(own.iter().filter(|(name, _)| !headers.iter().any(|(other, _)| other == name)).chain(headers.iter().filter(|(_, value)| !value.is_empty())).map(|(name, value)| ((*name).to_string(), (*value).to_string())));
    Request { method: "POST".to_string(), target: "/wp-comments-post.php?a=\"><script>".to_string(), version: "HTTP/1.1".to_string(), headers: all }
}

fn typed(headers: &[(&str, &str)], body: &str) -> Typed {
    read(&request(headers, body), true, &mut body.as_bytes())
}

#[test]
fn a_form_of_the_site_stands_on_the_page_and_can_be_sent_again() {
    let found = typed(&[], FORM);
    let Typed::Form { fields, .. } = &found else { panic!("{found:?}") };
    assert_eq!(fields.len(), 5);
    assert_eq!(fields[0], ("comment".to_string(), "Nice shop,\r\n<b>really</b>".to_string()));
    let page = form(&found, "Again", "Send");
    assert!(page.contains("<textarea name=\"comment\" rows=\"6\">\nNice shop,\r\n&lt;b&gt;really&lt;/b&gt;</textarea>"), "{page}");
    assert!(page.contains("name=\"_wpnonce\" rows=\"6\" hidden>\n0a1b<") && page.contains("name=\"email\"") && page.ends_with("<button>Send</button></form>"), "{page}");
    assert!(page.contains("action=\"/wp-comments-post.php?a=&quot;&gt;&lt;script&gt;\""), "{page}");
    assert_ne!(typed(&[("Sec-Fetch-Site", "same-origin")], FORM), Typed::NotShown);
}

/// One press on this page is a request of the site itself, so it must not carry what somebody else wrote.
#[test]
fn a_form_of_another_site_is_not_shown() {
    for headers in [&[("Origin", "https://evil.example")][..], &[("Origin", "")], &[("Origin", "null")], &[("Origin", "http://shop.example.org")], &[("Sec-Fetch-Site", "cross-site")], &[("Sec-Fetch-Site", "same-site")]] {
        assert_eq!(typed(headers, FORM), Typed::NotShown, "{headers:?}");
    }
}

#[test]
fn a_secret_a_file_a_part_and_too_much_are_not_shown() {
    for body in ["a=%00", "a=%zz", ""] {
        assert_eq!(typed(&[], body), Typed::NotShown, "{body}");
    }
    let with = |field: &str| typed(&[], &format!("comment=hello+you&{field}"));
    for field in ["pwd=x", "user_Password=x", "kennwort=x", "billing_card_number=4111", "two-factor-email-code=123456", "authcode=1", "pin=1", "ccnum=1", "kreditkarte=1", "n=4111+1111+1111+1111", "n=4111-1111-1111-1111", "n=4111%C2%A01111%C2%A01111%C2%A01111", "n=378282246310005", "Kontonummer=1", "pw=1"] {
        assert_eq!(with(field), Typed::NotShown, "{field}");
    }
    for field in ["shipping_postcode=10115", "billing_phone=%2B49+30+1234567890", "n=4111+1111+1111+1112", "ak_js=1766500000008", "csrf_token=ab", "n=0"] {
        assert_ne!(with(field), Typed::NotShown, "{field}");
    }
    assert_eq!(typed(&[], "add-to-cart=7&submit=Buy+it"), Typed::NotShown, "nobody wrote words");
    assert_ne!(typed(&[], "comment=hello+you&password="), Typed::NotShown, "a field that is left empty is no secret");
    assert_eq!(typed(&[("Content-Type", "multipart/form-data; boundary=x")], FORM), Typed::NotShown);
    assert_eq!(typed(&[("Content-Type", "application/json")], "{}"), Typed::NotShown);
    assert_eq!(typed(&[], &format!("a={}", "x".repeat(70_000))), Typed::NotShown);
    assert_eq!(read(&request(&[], FORM), true, &mut &FORM.as_bytes()[..20]), Typed::NotShown, "it broke off");
    let mut get = request(&[], FORM);
    get.method = "GET".to_string();
    assert_eq!(read(&get, true, &mut FORM.as_bytes()), Typed::NotShown);
    let mut sign_in = request(&[], FORM);
    sign_in.target = "/wp%2Dlogin.php?action=register".to_string();
    assert_eq!(read(&sign_in, true, &mut FORM.as_bytes()), Typed::NotShown);
}
