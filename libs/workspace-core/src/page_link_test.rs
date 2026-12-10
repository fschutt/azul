use super::*;

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TODAY: u32 = 20_833;

fn parse(text: &str) -> Outcome<(ShareLink, SharePart)> {
    parse_share_link(text, TODAY, &Limits::default())
}

fn refused(text: &str) -> String {
    parse(text).expect_err("a refusal").key
}

#[test]
fn a_link_of_the_token_server_is_read() {
    let (link, part) = parse(&format!("https://view.example.org/s/ab12cd#k={KEY}")).expect("a link");
    assert_eq!(link.visible, "https://view.example.org/s/ab12cd");
    assert_eq!(link.store, "view.example.org");
    assert_eq!(link.tail, "cdef");
    assert_eq!(link.made_on, TODAY);
    assert_eq!(part.fragment(), format!("k={KEY}"));
}

#[test]
fn a_link_with_the_address_of_the_list_names_the_host_that_stores_the_page() {
    let manifest = "https%3A%2F%2Fbucket.storage.example.org%2F.azlin%2Fshares%2Fx.azs%3FX-Amz-Signature%3Dabc";
    let (link, part) = parse(&format!("https://view.example.org/#m={manifest}&k={KEY}")).expect("a link");
    assert_eq!(link.visible, "https://view.example.org", "the closing slash goes");
    assert_eq!(link.store, "bucket.storage.example.org");
    assert!(part.fragment().contains("X-Amz-Signature"), "the signature goes to the key store, whole");
}

#[test]
fn the_tail_is_the_last_four_digits_in_lower_case() {
    let upper = KEY.to_uppercase();
    let (link, _) = parse(&format!("https://view.example.org/s/1#k={upper}")).expect("a link");
    assert_eq!(link.tail, "cdef");
}

#[test]
fn what_the_workspace_keeps_holds_no_digit_of_the_part_that_opens_the_page() {
    let (link, part) = parse(&format!("https://view.example.org/s/ab12cd#k={KEY}")).expect("a link");
    let saved = serde_json::to_string(&link).expect("saved");
    assert!(!saved.contains(&KEY[..32]), "no half of the key: {saved}");
    assert!(!saved.contains("k="));
    let shown = format!("{part:?}");
    assert!(!shown.contains(&KEY[..16]), "the debug text holds no digit of it: {shown}");
    assert!(shown.contains("characters"));
}

#[test]
fn the_link_is_made_again_from_the_visible_part_and_the_other_part() {
    let (link, part) = parse(&format!("https://view.example.org/s/ab12cd#k={KEY}")).expect("a link");
    assert_eq!(part.link(&link.visible).expose(), format!("https://view.example.org/s/ab12cd#k={KEY}"));
}

#[test]
fn spaces_around_a_pasted_link_are_not_part_of_it() {
    let (link, _) = parse(&format!("  https://view.example.org/s/ab12cd#k={KEY}\n")).expect("a link");
    assert_eq!(link.visible, "https://view.example.org/s/ab12cd");
}

#[test]
fn a_port_is_allowed_and_is_not_part_of_the_host() {
    let (link, _) = parse(&format!("https://view.example.org:8443/s/1#k={KEY}")).expect("a link");
    assert_eq!(link.store, "view.example.org");
    assert_eq!(link.visible, "https://view.example.org:8443/s/1");
}

#[test]
fn an_empty_text_is_refused() {
    assert_eq!(refused(""), "azworkspace-pages-link-empty");
    assert_eq!(refused("   \n"), "azworkspace-pages-link-empty");
}

#[test]
fn a_link_over_its_cap_is_refused_with_the_cap() {
    let limits = Limits { link_chars: 40, ..Limits::default() };
    let words = parse_share_link(&format!("https://view.example.org/s/1#k={KEY}"), TODAY, &limits).expect_err("too long");
    assert_eq!(words.key, "azworkspace-pages-link-too-long");
    assert_eq!(words.get("max"), Some("40"));
}

#[test]
fn a_link_at_its_cap_is_read() {
    let text = format!("https://view.example.org/s/1#k={KEY}");
    let limits = Limits { link_chars: text.chars().count(), ..Limits::default() };
    assert!(parse_share_link(&text, TODAY, &limits).is_ok());
}

#[test]
fn a_link_with_a_space_or_a_line_break_inside_is_refused() {
    assert_eq!(refused(&format!("https://view.example.org/s/1 #k={KEY}")), "azworkspace-pages-link-spaces");
    assert_eq!(refused(&format!("https://view.example.org/s/1\n#k={KEY}")), "azworkspace-pages-link-spaces");
    assert_eq!(refused(&format!("https://view.example.org/s/1\u{7}#k={KEY}")), "azworkspace-pages-link-spaces");
}

#[test]
fn only_an_https_address_is_a_link() {
    assert_eq!(refused(&format!("http://view.example.org/s/1#k={KEY}")), "azworkspace-pages-link-not-https");
    assert_eq!(refused(&format!("ftp://view.example.org/s/1#k={KEY}")), "azworkspace-pages-link-not-https");
    assert_eq!(refused(&format!("view.example.org/s/1#k={KEY}")), "azworkspace-pages-link-not-https");
    assert!(parse(&format!("HTTPS://View.Example.org/s/1#k={KEY}")).is_ok(), "the scheme and the host may be in capitals");
}

#[test]
fn a_user_name_in_the_address_is_refused() {
    assert_eq!(refused(&format!("https://anna:pw@view.example.org/s/1#k={KEY}")), "azworkspace-pages-link-credentials");
    assert_eq!(refused(&format!("https://anna@view.example.org/s/1#k={KEY}")), "azworkspace-pages-link-credentials");
}

#[test]
fn a_host_that_is_no_name_is_refused() {
    for host in ["198.51.100.7", "localhost", "view_example.org", "view..example.org", "view.example.org:", "view.example.org:80a", "[::1]", ""] {
        assert_eq!(refused(&format!("https://{host}/s/1#k={KEY}")), "azworkspace-pages-link-host", "{host}");
    }
}

#[test]
fn a_question_mark_before_the_hash_is_refused_so_that_nothing_that_opens_the_page_is_kept() {
    assert_eq!(refused(&format!("https://view.example.org/s/1?token=abc#k={KEY}")), "azworkspace-pages-link-query");
}

#[test]
fn a_link_with_no_hash_has_no_key() {
    assert_eq!(refused("https://view.example.org/s/1"), "azworkspace-pages-link-no-key");
}

#[test]
fn a_key_that_is_not_sixty_four_hex_digits_is_refused() {
    assert_eq!(refused("https://view.example.org/s/1#k="), "azworkspace-pages-link-key");
    assert_eq!(refused("https://view.example.org/s/1#k=abcdef"), "azworkspace-pages-link-key");
    assert_eq!(refused(&format!("https://view.example.org/s/1#k={}g", &KEY[..63])), "azworkspace-pages-link-key");
    assert_eq!(refused(&format!("https://view.example.org/s/1#k={KEY}0")), "azworkspace-pages-link-key");
    assert_eq!(refused(&format!("https://view.example.org/s/1#key={KEY}")), "azworkspace-pages-link-key");
    assert_eq!(refused("https://view.example.org/s/1#"), "azworkspace-pages-link-key");
}

#[test]
fn an_address_of_the_list_that_is_not_https_or_not_text_is_refused() {
    assert_eq!(refused(&format!("https://view.example.org/#m=http%3A%2F%2Fstore.example.org%2Fx&k={KEY}")), "azworkspace-pages-link-manifest");
    assert_eq!(refused(&format!("https://view.example.org/#m=%ZZ&k={KEY}")), "azworkspace-pages-link-manifest");
    assert_eq!(refused(&format!("https://view.example.org/#m=https%3A%2F%2F198.51.100.7%2Fx&k={KEY}")), "azworkspace-pages-link-manifest");
}

#[test]
fn no_refusal_holds_a_digit_of_the_link() {
    let texts = [
        format!("http://view.example.org/s/1#k={KEY}"),
        format!("https://a:b@view.example.org/s/1#k={KEY}"),
        format!("https://view.example.org/s/1?x=1#k={KEY}"),
        format!("https://198.51.100.7/s/1#k={KEY}"),
        format!("https://view.example.org/s/1#k={}", &KEY[..40]),
    ];
    for text in texts {
        let words = parse(&text).expect_err("a refusal");
        assert!(words.args.iter().all(|(_, v)| !v.contains("0123456789abcdef")), "{words}");
    }
}

#[test]
fn a_public_name_has_two_labels_no_underscore_and_is_no_address() {
    let limits = Limits::default();
    assert_eq!(public_name("WWW.Example.org.", &limits).as_deref(), Some("www.example.org"));
    for text in ["localhost", "198.51.100.7", "a_b.example.org", "", "-a.example.org", "a..example.org"] {
        assert_eq!(public_name(text, &limits), None, "{text}");
    }
}
