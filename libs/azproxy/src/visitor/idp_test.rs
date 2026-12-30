use serde_json::json;

use super::*;

#[test]
fn an_address_is_encoded_and_a_claim_is_found_in_a_list() {
    assert_eq!(encoded("/a b?c=d&e=ü"), "%2Fa%20b%3Fc%3Dd%26e%3D%C3%BC");
    assert!(holds(&json!(["a", "b"]), "b") && holds(&json!(true), "true") && holds(&json!(5), "5"));
    assert!(!holds(&json!([["b"]]), "b") && !holds(&json!({"b": 1}), "b") && !holds(&json!("ab"), "b") && !holds(&Value::Null, ""));
}

#[test]
fn only_a_provider_on_https_or_on_this_computer_is_asked() {
    for good in ["https://id.example.org", "https://id.example.org:8443/realms/x", "http://127.0.0.1:9000", "http://localhost:9000/a"] {
        assert!(web_address(good), "{good}");
    }
    for bad in ["http://id.example.org", "http://127.0.0.1.evil.example", "http://127.0.0.1@evil.example/", "ftp://a", "https://", "https:///x", "https://a b", "https://a/#x"] {
        assert!(!web_address(bad), "{bad}");
    }
    assert!(web_address_with_query("https://id.example.org/a?p=B2C") && !web_address_with_query("https://id.example.org/a?p=\"x"));
}

#[test]
fn an_address_that_the_provider_did_not_check_is_no_claim_and_names_no_member() {
    let mut idp = Idp { issuer: "https://id.example.org".to_string(), client_id: "shop".to_string(), client_secret: None, name: String::new(), scopes: "openid".to_string(), classical: false, trust_email: false, claims: [("user.email", "email"), ("boss", "email=boss@example.org"), ("user.group", "groups")].iter().map(|(name, from)| ((*name).to_string(), (*from).to_string())).collect() };
    let team = vec![Member { id: "boss".to_string(), name: String::new(), email: "boss@example.org".to_string(), groups: Vec::new() }];
    let token = |claims: Value| claims.as_object().unwrap().clone();
    let names = |idp: &Idp, claims: Value| mapped(idp, &token(claims)).keys().cloned().collect::<Vec<_>>();
    let typed = json!({"email": "boss@example.org", "email_verified": false, "groups": ["a"]});
    let silent = json!({"email": "boss@example.org", "groups": ["a"]});
    let checked = json!({"email": "boss@example.org", "email_verified": "true", "groups": ["a"]});
    for claims in [&typed, &silent] {
        assert_eq!(names(&idp, claims.clone()), ["user.group"]);
        assert!(member(&idp, &team, &token(claims.clone())).is_none());
    }
    assert_eq!(names(&idp, checked.clone()), ["boss", "user.email", "user.group"]);
    assert!(member(&idp, &team, &token(checked)).is_some());
    idp.trust_email = true;
    assert!(names(&idp, silent.clone()).contains(&"user.email".to_string()) && member(&idp, &team, &token(silent)).is_some());
}

/// The document of the provider was changed by somebody else: the server must not ask its own services.
#[test]
fn an_address_in_the_network_of_the_server_counts_only_when_the_owner_entered_such_a_provider() {
    for inside in ["http://127.0.0.1:9000/token", "http://localhost/a", "https://192.168.1.5:8443", "https://[::1]:9000/keys", "https://[::ffff:10.0.0.1]/", "https://169.254.169.254/a", "https://box.lan", "https://Keycloak", "https://a.internal./x", "https://127.1/", "https://0x7f.0.0.1/", "https://2130706433/"] {
        assert_eq!(leads(inside), Leads::Inside, "{inside}");
    }
    for outside in ["https://id.example.org", "https://id.example.org:8443/realms/x?p=1", "https://203.0.114.7/keys", "https://1.example"] {
        assert_eq!(leads(outside), Leads::Outside, "{outside}");
    }
}

/// A provider whose document names `token` as the address for the code.
struct Document {
    issuer: &'static str,
    token: &'static str,
}

impl Transport for Document {
    fn send(&self, call: &HttpCall) -> Result<azul_storage::HttpReply, String> {
        assert!(call.url.ends_with("/.well-known/openid-configuration"), "nothing else is asked: {}", call.url);
        let body = json!({"issuer": self.issuer, "authorization_endpoint": "https://id.example.org/authorize", "token_endpoint": self.token, "jwks_uri": "http://127.0.0.1:6379/"}).to_string().into_bytes();
        Ok(azul_storage::HttpReply { status: 200, headers: Vec::new(), body })
    }
}

#[test]
fn a_document_with_an_inner_address_is_refused_before_that_address_is_asked() {
    let idp = Idp { issuer: "https://id.example.org".to_string(), client_id: "shop".to_string(), client_secret: None, name: String::new(), scopes: "openid".to_string(), classical: false, trust_email: false, claims: Default::default() };
    for (token, word) in [("https://10.0.0.7/token", "token_endpoint"), ("https://id.example.org/token", "jwks_uri")] {
        let why = Provider::probe(&idp, &Document { issuer: "https://id.example.org", token }, 0).unwrap_err();
        assert!(why.contains("in the network of this server") && why.contains(word), "{why}");
    }
}
