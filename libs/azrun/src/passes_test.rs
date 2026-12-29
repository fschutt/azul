use super::*;

fn asked(method: &str) -> Request {
    Request { method: method.to_string(), target: "/".to_string(), version: "HTTP/1.1".to_string(), headers: Vec::new() }
}

#[test]
fn what_a_front_server_says_of_a_visitor_does_not_come_from_the_visitor() {
    let get = asked("GET");
    for name in [
        "X-Original-URL", "X-Rewrite-URL", "X-Original-Host", "X-Host", "X-HTTP-Host-Override", "X-Script-Name", "X-Middleware-Subrequest", "X-Middleware-Rewrite", "X-Invoke-Path", "X-Matched-Path", "Client-IP", "True-Client-IP", "X-Client-IP",
        "CF-Connecting-IP", "CF-Connecting-IPv6", "Fastly-Client-IP", "X-Azure-ClientIP", "X-Real-IP", "X-Cluster-Client-Ip", "X-Forwarded-For", "X-Forwarded-Host", "X-Forwarded-Proto", "X-Forwarded-Port", "X-Forwarded-Prefix", "X-Forwarded-Scheme", "X-Forwarded-Server", "X-Forwarded", "Forwarded", "Forwarded-For", "X-Remote-User", "Remote-User", "X-Auth-Request-Email", "X-Authenticated-User",
        "X-Client-Cert", "SSL-Client-Verify", "X-SSL-Client-S-DN", "Cf-Access-Authenticated-User-Email", "Proxy", "Proxy-Authorization", "X-Proxy-User", "X-Accel-Redirect", "X-Azrun-Site", "X-Azproxy-Everybody", "Range", "If-Range", "Host", "Cookie", "",
    ] {
        assert!(!passes(name, &get), "{name}");
        assert!(!passes(&name.to_ascii_uppercase(), &get), "{name}");
    }
    // PHP has one name for these and for the ones above, so no spelling with another sign passes, whatever it says.
    for name in ["X_Original_URL", "X.Original-URL", "Client_IP", "X-Forwarded.For", "X_WP_Nonce", "Accept Language", "X-\u{fc}"] {
        assert!(!passes(name, &get), "{name}");
    }
}

#[test]
fn what_browsers_pages_and_services_send_reaches_the_app() {
    let post = asked("POST");
    for name in [
        "Accept", "Accept-Language", "User-Agent", "Referer", "Origin", "Cache-Control", "Pragma", "Content-Type", "Content-Encoding", "Content-Language", "Authorization", "DNT", "Priority", "Sec-Fetch-Site", "Sec-CH-UA", "Upgrade-Insecure-Requests", "Access-Control-Request-Method",
        "If-None-Match", "If-Modified-Since", "Last-Event-ID", "Save-Data", "Traceparent", "X-Requested-With", "X-WP-Nonce", "X-CSRF-Token", "X-XSRF-TOKEN", "X-HTTP-Method-Override", "HX-Request", "HX-Current-URL", "X-Inertia", "X-Livewire", "Turbo-Frame", "RSC", "Next-Action",
        "X-Nextjs-Data", "Idempotency-Key", "X-API-Key", "X-Auth-Token", "X-User-Id", "Stripe-Signature", "X-Hub-Signature-256", "X-GitHub-Event", "PayPal-Transmission-Id", "Depth", "Destination", "Overwrite", "Lock-Token", "SOAPAction", "X-Shipping-Zip", "X-Client-Info",
    ] {
        assert!(passes(name, &post), "{name}");
    }
    assert!(!passes("X-HTTP-Method-Override", &asked("GET")) && !passes("X-Method-Override", &asked("HEAD")), "who reads does not write");
}
