//! What the tests of the pages share: a version of a site with an app, and an app that is a function.

use std::sync::{Arc, Mutex};

use azul_storage::testing::TempDir;

use super::{
    ask::Ask,
    render::{Answer, App, By, Times},
    rules::{Again, Rules},
    Id, Kept,
};
use crate::{
    fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE},
    site::Site,
};

pub fn text(kind: &str, more: &str) -> String {
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"{kind}\"\n\n[routes]\n{}{more}",
        if kind == "wasix" {
            format!(
                "deny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n",
                "f2".repeat(32)
            )
        } else {
            String::new()
        }
    )
}

/// A version of a site with these files.
pub fn version(dir: &TempDir, number: u64, text: &str, files: &[(&str, &[u8])]) -> Arc<Site> {
    let keys = keyset();
    let (bytes, _) = container_with(&keys, text, SITE, number, files);
    let folder = dir.path().join(format!("v{number}"));
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    Arc::new(Site::load_with(&folder, Some(&crate::limits::Limits::default())).unwrap())
}

/// A version of a site with an app.
pub fn app_version(dir: &TempDir, number: u64) -> Arc<Site> {
    version(dir, number, &text("wasix", ""), &[("index.php", b"<?php"), ("static/a.css", b"body{}"), ("static/b.js", b"1")])
}

/// Rules with one time for every page that no row names.
pub fn rules(again: Again) -> Rules {
    Rules::rows(&[("/never/*", Again::Never, false), ("/calm", again, false)], again, &[], 0)
}

/// A memory whose live version is `site`, with these rules.
pub fn kept(site: &Arc<Site>, rules: Rules) -> Kept {
    let kept = Kept::default();
    kept.set_host(HOST);
    kept.go_live(Some(site), &[]);
    kept.set_rules(&site.root, rules);
    kept
}

type Says = Box<dyn Fn(&azrun::http::Request, usize) -> Vec<u8> + Send + Sync>;

/// An app that answers what a function says; it is told how many requests came before.
pub struct Told {
    says: Says,
    pub asked: Mutex<Vec<String>>,
}

pub fn told(says: impl Fn(&azrun::http::Request, usize) -> Vec<u8> + Send + Sync + 'static) -> Told {
    Told { says: Box::new(says), asked: Mutex::default() }
}

impl Told {
    pub fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl App for Told {
    fn is_page(&self, _site: &Arc<Site>, text: &str) -> bool {
        !text.starts_with("/static/")
    }

    fn ask(&self, _site: &Arc<Site>, request: &azrun::http::Request, _secure: bool, _most: usize) -> Answer {
        let count = {
            let mut asked = self.asked.lock().unwrap();
            asked.push(request.target.clone());
            asked.len()
        };
        let mut bytes = (self.says)(request, count);
        // As the runner does for an app that says how long its answer is. One that ends with the connection does not say it.
        if let Some(length) = super::copy::body_of(&bytes).filter(|(head, _)| !["Content-Length", "Connection: close"].iter().any(|line| String::from_utf8_lossy(head).contains(line))).map(|(_, body)| body.len()) {
            let at = bytes.windows(2).position(|window| window == b"\r\n").unwrap() + 2;
            bytes.splice(at..at, format!("Content-Length: {length}\r\n").into_bytes());
        }
        Answer { whole: !bytes.is_empty(), bytes, by: By::App, added: Vec::new(), why: None }
    }
}

pub fn html(body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{body}").into_bytes()
}

pub fn id(site: &Site, text: &str) -> Id {
    Id { root: site.root, text: Arc::from(text), door: super::ask::Door::default() }
}

pub fn ask(path: &'static str) -> Ask<'static> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    Ask { path, query, host: HOST, keep_alive: true, ..Ask::default() }
}

pub fn at(now: u64) -> Times {
    Times { now, now_ms: now * 1000 }
}

/// Puts a page with a body of `len` bytes into the memory of a site, as a render does. Returns the bytes that it takes there.
pub fn put(shared: &crate::server::Shared, text: &str, len: usize) -> Option<usize> {
    let site = shared.get().unwrap();
    shared.kept.set_rules(&site.root, rules(Again::Every(100)));
    let app = told(move |_, _| [&b"HTTP/1.1 200 OK\r\nContent-Type: image/x\r\n\r\n"[..], "a".repeat(len).as_bytes()].concat());
    match super::render::page(&shared.kept, &app, &id(&site, text), super::ask::Class::default(), super::render::Haste::Nobody, at(1)).end {
        super::End::Kept(copy) => Some(copy.bytes()),
        _ => None,
    }
}
