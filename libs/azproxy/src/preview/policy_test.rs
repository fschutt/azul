use super::*;

const HASH: &str = "'sha256-abc='";

/// `(the policy, what the preview sends, what would have stopped the reload)`
#[test]
fn a_policy_is_opened_where_it_stops_the_reload_and_nowhere_else() {
    for (policy, sent, stops) in [
        ("script-src 'self'; img-src *", "script-src 'self' 'sha256-abc='; img-src *", vec![Stop::Script]),
        ("default-src 'self'", "default-src 'self'; script-src 'self' 'sha256-abc='", vec![Stop::Script]),
        ("default-src 'none'; style-src 'self'", "default-src 'none'; style-src 'self'; script-src 'sha256-abc='; connect-src 'self'", vec![Stop::Script, Stop::Connect]),
        ("script-src 'nonce-xyz' 'strict-dynamic'; connect-src https://api.example.org", "script-src 'nonce-xyz' 'strict-dynamic' 'sha256-abc='; connect-src https://api.example.org 'self'", vec![Stop::Script, Stop::Connect]),
        ("Script-Src 'none' ; script-src-elem 'self'", "script-src 'none'; script-src-elem 'self' 'sha256-abc='", vec![Stop::Script]),
        ("script-src", "script-src 'sha256-abc='", vec![Stop::Script]),
        // 'unsafe-inline' does not count beside a nonce or a hash.
        ("script-src 'unsafe-inline' 'nonce-xyz'", "script-src 'unsafe-inline' 'nonce-xyz' 'sha256-abc='", vec![Stop::Script]),
        // Only the first of two directives with one name counts.
        ("connect-src 'none'; connect-src *", "connect-src 'self'; connect-src *", vec![Stop::Connect]),
        // Two policies in one header: each has to agree.
        ("script-src 'self', connect-src https:", "script-src 'self' 'sha256-abc=', connect-src https: 'self'", vec![Stop::Script, Stop::Connect]),
    ] {
        assert_eq!(open(policy, HASH), Opened { value: sent.to_string(), stops: stops.into_iter().collect() }, "{policy}");
    }
}

#[test]
fn a_policy_that_lets_the_script_run_stays_letter_for_letter() {
    for policy in [
        "",
        "img-src  'self' ;frame-ancestors 'none';",
        // A hash here would take 'unsafe-inline' away, and with it the scripts of the site.
        "default-src 'self' 'unsafe-inline'",
        "script-src * 'unsafe-inline'; connect-src *",
        "sandbox allow-scripts allow-same-origin",
    ] {
        assert_eq!(open(policy, HASH), Opened { value: policy.to_string(), stops: BTreeSet::new() }, "{policy}");
    }
}

#[test]
fn a_sandbox_is_not_opened_and_the_terminal_says_to_reload_by_hand() {
    for policy in ["sandbox; script-src 'self'", "sandbox allow-scripts", "script-src 'self', sandbox allow-same-origin"] {
        let opened = open(policy, HASH);
        assert_eq!(opened.value, policy);
        assert!(sentence(&opened.stops).ends_with("reload it by hand."), "{policy}");
    }
}

#[test]
fn a_policy_in_a_meta_tag_is_seen() {
    for page in ["<META HTTP-EQUIV='Content-Security-Policy' content=\"script-src 'self'\">", "<head><meta charset=utf-8><meta\n content=\"default-src 'none'\"\n http-equiv=content-security-policy>"] {
        assert!(is_in_page(page.as_bytes()), "{page}");
    }
    for page in ["", "<meta charset=utf-8><p>http-equiv=\"Content-Security-Policy\"</p>", "<meta name=description content=\"content-security-policy\">", "<meta http-equiv=refresh content=5>"] {
        assert!(!is_in_page(page.as_bytes()), "{page}");
    }
}

#[test]
fn the_sentence_names_what_is_added_and_that_servers_send_the_policy_as_it_is() {
    let said = |stops: &[Stop]| sentence(&stops.iter().copied().collect());
    assert_eq!(said(&[Stop::Script]), "The Content-Security-Policy of a page would stop the reload. The preview adds the hash of its script to script-src; your servers send the policy as you wrote it.");
    let both = said(&[Stop::Connect, Stop::Script]);
    assert!(both.contains("the hash of its script to script-src and 'self' to connect-src;") && both.ends_with("and there the page cannot send requests to its own site."), "{both}");
}
