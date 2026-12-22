use super::*;
use crate::{fleet::FleetBackend, fleet_fake::FakeFleet, limits::Limits};

fn world(limits: &Limits) -> (Workspace, Id) {
    let mut workspace = Workspace::made_by("me");
    let c = PagesCtx { actor: "account:me", today: 1, limits };
    workspace.take_over(&c, None, &FakeFleet::new().import("/x").unwrap(), 1).unwrap();
    let id = workspace.networks.list[0].id.clone();
    (workspace, id)
}

fn file(path: &str, version: u64) -> PageFile {
    PageFile { path: path.to_string(), name: "Blog".to_string(), version, bytes: 10 * version, modified: version, publisher: "ab".repeat(32), ..PageFile::default() }
}

#[test]
fn a_file_becomes_a_page_that_knows_where_it_is_and_a_second_push_updates_it() {
    let limits = Limits::default();
    let (mut workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let plan = workspace.plan_push(&c, &file("/home/me/blog.sdt", 1), "Blog.Example.org", &network).unwrap();
    assert_eq!((plan.host.as_str(), plan.network.as_str(), plan.proxies.len()), ("blog.example.org", "mesh", 2));
    assert!(workspace.pages.list.is_empty(), "a plan changes nothing");
    let id = workspace.note_pushed(&c, &file("/home/me/blog.sdt", 1), "Blog.Example.org", &network).unwrap();
    let page = workspace.page(&id).unwrap();
    assert_eq!((page.name.as_str(), page.file.as_str(), page.address.as_str(), page.networks.len()), ("Blog", "blog.sdt", "blog.example.org", 1));
    assert_eq!(workspace.note_pushed(&c, &file("/home/me/blog.sdt", 2), "blog.example.org", &network).unwrap(), id);
    assert_eq!((workspace.pages.list.len(), workspace.page(&id).unwrap().source.as_ref().unwrap().version), (1, 2));
}

#[test]
fn two_files_of_one_name_are_two_pages() {
    let limits = Limits::default();
    let (mut workspace, network) = world(&limits);
    let c = PagesCtx { actor: "account:me", today: 1, limits: &limits };
    workspace.note_pushed(&c, &file("/a/site.sdt", 1), "a.example.org", &network).unwrap();
    workspace.note_pushed(&c, &file("/b/site.sdt", 1), "b.example.org", &network).unwrap();
    assert_eq!(workspace.pages.list.len(), 2);
    assert_eq!(workspace.plan_push(&c, &file("/c/site.sdt", 1), "no name", &network).unwrap_err().key, "azworkspace-pages-address-invalid");
    assert_eq!(workspace.plan_push(&c, &file("/c/site.sdt", 1), "c.example.org", "net-99").unwrap_err().key, "azworkspace-file-no-servers");
}

#[test]
fn a_file_on_the_disk_is_the_same_changed_or_gone() {
    let source = PageSource { path: "/a".to_string(), bytes: 10, modified: 5, ..PageSource::default() };
    assert_eq!([source.on_disk(Some((10, 5))), source.on_disk(Some((10, 6))), source.on_disk(None)], [OnDisk::Same, OnDisk::Changed, OnDisk::Gone]);
    assert_eq!((file_name("/a/b.sdt"), file_name("C:\\x\\b.sdt")), ("b.sdt", "b.sdt"));
}
