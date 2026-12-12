//! A workspace with pages for the pictures and the tests of the screens: three Pages VMs and six
//! pages, one of each state the list can show. Documentation addresses only, a share link whose
//! key is a run of the same digit, and a day that is fixed, so the pictures do not move.

use crate::{
    admin_model::{NewServer, Person, Role, ServerRole, Workspace},
    checks::{Check, Level},
    groups::day_of,
    limits::Limits,
    pages::{PageMode, PagesCtx},
    runners_sample::sample_with_runners,
    words::Words,
};

/// The key of the sample share links: sixty-four times the same digit, so that it is no key.
const SAMPLE_KEY: &str = "1111111111111111111111111111111111111111111111111111111111111111";

/// The runners sample with pages: the first owner has set them up.
#[must_use]
pub fn sample_with_pages() -> Workspace {
    let mut ws = sample_with_runners();
    let limits = Limits::default();
    let seconds = 1_800_000_000;
    let today = day_of(seconds);
    let actor = ws.people.iter().find(|p| p.role == Role::Owner).map(Person::address).unwrap_or_default();
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    let mut vms = Vec::new();
    for (name, host) in [("Pages VM 1", "198.51.100.31"), ("Pages VM 2", "198.51.100.32"), ("Pages VM 3", "198.51.100.33")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
        if let Ok(added) = ws.add_server(new, &limits) {
            vms.push(added.id);
        }
    }
    for (at, id) in vms.iter().enumerate() {
        if let Some(server) = ws.server_mut(id) {
            server.ipv4 = Some(server.host.clone());
            server.install.version = Some("azpageproxy 0.3.1".to_string());
            server.checked_at = seconds;
            server.checks = if at < 2 {
                vec![Check::new("report", Level::Ok, Words::new("azworkspace-pages-vm-reporting"))]
            } else {
                vec![Check::new("report", Level::Fail, Words::new("azworkspace-pages-vm-no-report"))]
            };
        }
    }
    let [Some(first), Some(second), Some(third)] = [vms.first(), vms.get(1), vms.get(2)] else {
        return ws;
    };
    let mut pages: Vec<String> = Vec::new();
    let rows = [
        ("Company site", "Site.sdt", PageMode::Proxy, "www.example.org", vec![first, second], 4_u32, Some(today + 60)),
        ("Documentation", "Docs.sdt", PageMode::Proxy, "docs.example.org", vec![first], 3, Some(today + 9)),
        ("Press kit", "Press.sdt", PageMode::Proxy, "press.example.org", vec![third], 2, Some(today + 80)),
        ("Product launch", "Launch.sdt", PageMode::Link, "", Vec::new(), 2, None),
        ("Handbook", "Handbook.sdt", PageMode::Link, "", Vec::new(), 0, None),
        ("Old campaign", "Campaign.sdt", PageMode::Link, "", Vec::new(), 1, None),
    ];
    for (name, file, mode, address, on, versions, cert) in rows {
        let Ok(added) = ws.add_page(&c, name, file, mode) else { continue };
        for n in 0..versions {
            let day = today.saturating_sub(10 * (versions - n));
            let _ = ws.note_page_version(&added.id, day, &limits);
        }
        if mode == PageMode::Proxy {
            let _ = ws.set_page_address(&c, &added.id, address);
            for vm in on {
                let _ = ws.set_page_vm(&c, &added.id, vm, true);
            }
            let _ = ws.note_page_certificate(&added.id, cert);
        }
        pages.push(added.id);
    }
    if let Some(launch) = pages.get(3) {
        let _ = ws.set_page_link(&c, launch, &format!("https://view.example.org/s/9f3a1c#k={SAMPLE_KEY}"));
    }
    if let Some(old) = pages.get(5) {
        let _ = ws.set_page_link(&c, old, &format!("https://view.example.org/s/4be207#k={SAMPLE_KEY}"));
        let _ = ws.set_page_paused(&c, old, true);
    }
    ws
}

#[cfg(test)]
#[path = "pages_sample_test.rs"]
mod pages_sample_test;
