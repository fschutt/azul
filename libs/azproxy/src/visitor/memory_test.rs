//! The memory of the pages ([`crate::kept`]) answers before the gate of the sign-in is asked. These tests hold it to the same judgement: it gives
//! nobody what needs a sign-in, whatever it holds, and it has no such page made.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use serde_json::json;

use super::{
    owner::Change,
    testbed::{talk, users, Bed, NOW, WWW},
    State,
};
use crate::{
    fixtures::HOST,
    kept::{
        ask::Class,
        bed::{ask, at, html, id, rules, told},
        copy::Kind,
        fixed,
        render::{page, Haste},
        rules::Again,
        serve::{first, page_of, Found, Seat},
        End,
    },
    limits::Limits,
    site::Site,
    sites::Sites,
};

/// The ways to write the address of the page behind the gate, and the addresses that the proxy answers itself.
static CLOSED: [&str; 18] = [
    "/members/",
    "/members",
    "/members/index.html",
    "/members/index.html?x=1",
    "/MEMBERS/index.html",
    "/Members/",
    "/%6dembers/index.html",
    "/members%2Findex.html",
    "/./members/index.html",
    "/x/../members/index.html",
    "/x//members/index.html",
    "/members;a=b/index.html",
    // A rewrite that leads there.
    "/open",
    "/_azl/azl.js",
    "/_azl/auth/sign-in",
    "/%5Fazl/azl.js",
    "/_azl/rt/x.js",
    "/_azl",
];

/// What a listener would answer from memory for this address.
fn from_memory(seat: &mut Seat, sites: &Sites, target: &str) -> Option<String> {
    from_memory_of(HOST, seat, sites, target)
}

fn from_memory_of(host: &str, seat: &mut Seat, sites: &Sites, target: &str) -> Option<String> {
    let mut out = Vec::new();
    let body = seat.give(sites, format!("GET {target} HTTP/1.1\r\nHost: {host}").as_bytes(), None, None, false, false, NOW, true, &mut out)?.body.map(|body| body.to_vec());
    out.extend_from_slice(&body.unwrap_or_default());
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[test]
fn a_file_behind_the_gate_is_never_answered_from_memory_however_its_address_is_written() {
    let bed = Bed::new(1, &users());
    let node = &bed.nodes[0];
    // With the bodies of its files in memory, as a proxy loads it.
    let site = Arc::new(Site::load_with(node.shared.get().unwrap().dir(), Some(&Limits::default())).unwrap());
    node.shared.set_arc(Arc::clone(&site));
    let sites = Arc::clone(&node.sites);
    node.shared.show_kept(NOW);
    let files = fixed::files_of(&site, &BTreeSet::new(), sites.pins());
    assert!(files.contains_key("/members/index.html") && files.contains_key("/index.html"), "the test is worth something only when the memory holds both");
    node.shared.kept.set_files(&site.root, files);
    let mut seat = Seat::default();
    for target in CLOSED {
        assert_eq!(from_memory(&mut seat, &sites, target), None, "{target}");
        // And over the wire, where the memory answers first and the gate after it.
        let answer = talk(node.addr, format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
        assert!(!answer.contains("<h1>members"), "{target}: {answer}");
    }
    assert!(from_memory(&mut seat, &sites, "/").unwrap().contains("<h1>front"), "what is open comes from memory");
    // The owner opens the site, and closes it again: each holds from that moment.
    bed.change(&Change::Settings(json!({"mode": "anonymous"})));
    assert!(from_memory(&mut seat, &sites, "/members/index.html").unwrap().contains("<h1>members"));
    bed.change(&Change::Settings(users()));
    assert_eq!(from_memory(&mut seat, &sites, "/members/index.html"), None);
    // Settings that nobody can read close all of it.
    node.shared.visitor.set_state(State::Broken);
    for target in ["/", "/index.html", "/style.css", "/members/"] {
        assert_eq!(from_memory(&mut seat, &sites, target), None, "{target}");
    }
}

#[test]
fn a_page_of_an_app_behind_the_gate_is_not_made_and_one_that_was_kept_before_is_given_to_nobody() {
    let bed = Bed::app(&json!({"mode": "anonymous"}));
    let node = &bed.nodes[0];
    let site = node.shared.get().unwrap();
    let sites = Arc::clone(&node.sites);
    node.shared.show_kept(NOW);
    let kept = &node.shared.kept;
    kept.set_rules(&site.root, rules(Again::Every(100)));
    let app = told(|request, _| html(&format!("secret {}", request.target)));
    let times = at(NOW);
    let mut seat = Seat::default();
    // While everybody may see it, it is a page like any other.
    for path in ["/members/x", "/members/y", "/news"] {
        assert!(matches!(first(kept, &app, &id(&site, path), &ask(path), None, Duration::from_secs(5), times), Found::Copy { .. }));
        assert!(from_memory(&mut seat, &sites, path).is_some());
    }
    bed.change(&Change::Settings(users()));
    assert_eq!(from_memory(&mut seat, &sites, "/members/x"), None, "from the moment on");
    assert!(from_memory(&mut seat, &sites, "/news").is_some());
    let asked = app.count();
    for path in ["/members/x", "/members/new", "/MEMBERS/x", "/index.php/members/x", "/a/../members/x", "/%6dembers/x", "/_azl/auth/account", "/%5fazl/azl.js"] {
        assert!(page_of(kept, &site, &ask(path), false, NOW).is_none(), "{path}");
        assert!(matches!(page(kept, &app, &id(&site, path), Class::default(), Haste::Nobody, times).end, End::Private(_)), "{path}");
    }
    assert_eq!(app.count(), asked, "the app is not even asked for them: the renderer has no session");
    // A copy from before goes when somebody wants to make its page again, and the others at the next look.
    assert_eq!(kept.size().0, 2, "/members/y and /news");
    let _ = kept.due(NOW + 1, 1_000, 10);
    assert_eq!(kept.size().0, 1);
    node.shared.visitor.set_state(State::Broken);
    assert_eq!(from_memory(&mut seat, &sites, "/news"), None);
    assert!(page_of(kept, &site, &ask("/news"), false, NOW).is_none());
}

/// `example.org` and `www.example.org` are one site: what is closed at the one is given from the memory of neither.
#[test]
fn what_another_host_of_the_site_closes_is_not_given_from_the_memory_of_this_one() {
    for settings in [json!({"mode": "anonymous"}), json!(null)] {
        let (main, www) = (Bed::new(1, &users()), Bed::new(1, &json!({"mode": "anonymous"})));
        let node = &www.nodes[0];
        if settings.is_null() {
            // A host that never had settings of its own.
            node.shared.visitor.set_state(State::Off);
        }
        let site = Arc::new(Site::load_with(node.shared.get().unwrap().dir(), Some(&Limits::default())).unwrap());
        let sites = Arc::clone(&node.sites);
        sites.remove(HOST);
        sites.add(WWW, Arc::clone(&node.shared));
        node.shared.set_arc(Arc::clone(&site));
        node.shared.kept.set_files(&site.root, fixed::files_of(&site, &BTreeSet::new(), sites.pins()));
        let mut seat = Seat::default();
        let mut there = |target: &str| from_memory_of(WWW, &mut seat, &sites, target).is_some();
        assert!(there("/members/index.html") && there("/"), "alone it is a site for everybody");
        sites.add(HOST, Arc::clone(&main.nodes[0].shared));
        assert!(!node.shared.is_alone());
        for target in CLOSED {
            assert!(!there(target), "{target}");
        }
        assert!(there("/") && there("/style.css"), "what is open there is open here");
        main.nodes[0].shared.visitor.set_state(State::Broken);
        assert!(!there("/") && !there("/style.css"), "settings that cannot be read close both");
        sites.remove(HOST);
        assert!(there("/members/index.html"), "a host that does not run here closes nothing");
    }
}

/// The short way past the judgement is for a site that has no other host, whatever version comes.
#[test]
fn a_site_counts_as_alone_only_while_no_version_of_it_names_another_host() {
    let dir = azul_storage::testing::TempDir::new("kept");
    let text = crate::kept::bed::text("static", "");
    let files: [(&str, &[u8]); 1] = [("index.html", b"x")];
    let one = crate::kept::bed::version(&dir, 1, &text, &files);
    let two = crate::kept::bed::version(&dir, 2, &text.replace(&format!("[\"{HOST}\"]"), &format!("[\"{HOST}\", \"{WWW}\"]")), &files);
    let shared = Arc::new(crate::server::Shared::new(None));
    shared.set_arc(Arc::clone(&one));
    assert!(!shared.is_alone(), "it does not know its own name yet");
    let sites = Sites::new();
    sites.add(HOST, Arc::clone(&shared));
    assert!(shared.is_alone());
    shared.set_arc(Arc::clone(&two));
    assert!(!shared.is_alone());
    let other = Sites::new();
    let shared = Arc::new(crate::server::Shared::new(None));
    shared.set_arc(one);
    other.add(WWW, Arc::clone(&shared));
    assert!(!shared.is_alone(), "a version that names only a host that this one is not");
}

/// A version may have files in the folder of the proxy. They never stand in front of what the proxy answers there.
#[test]
fn nothing_of_a_site_stands_in_front_of_the_sign_in() {
    let dir = azul_storage::testing::TempDir::new("kept");
    let files: [(&str, &[u8]); 4] = [("index.html", b"x"), ("_azl/azl.js", b"mine"), ("_azl/auth/sign-in", b"mine"), ("_azl/rt/abc/php.wasm", b"wasm")];
    let site = crate::kept::bed::version(&dir, 1, &crate::kept::bed::text("static", ""), &files);
    let held = fixed::files_of(&site, &BTreeSet::new(), &fixed::Pins::default());
    let mut names: Vec<&str> = held.keys().map(|name| &**name).collect();
    names.sort_unstable();
    assert_eq!(names, ["/", "/_azl/rt/abc/php.wasm", "/index.html"]);
    assert!(held.values().all(|copy| copy.kind == Kind::File));
}
