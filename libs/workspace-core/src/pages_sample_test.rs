use super::*;

fn today() -> u32 {
    day_of(1_800_000_000)
}

#[test]
fn the_sample_has_three_pages_vms_and_six_pages() {
    let ws = sample_with_pages();
    assert_eq!(ws.pages_vm_servers().len(), 3);
    assert_eq!(ws.pages.list.len(), 6);
    assert_eq!(ws.pages.list.iter().filter(|p| p.mode == PageMode::Proxy).count(), 3);
    assert_eq!(ws.runner_servers().len(), 3, "the runners of the sample before it are still there");
}

#[test]
fn the_list_shows_one_page_of_each_state() {
    let ws = sample_with_pages();
    let states: Vec<(Level, String)> = ws.page_rows(today()).into_iter().map(|r| (r.level, r.state.key)).collect();
    let expected = [
        (Level::Ok, "azworkspace-pages-state-proxy-ok"),
        (Level::Warn, "azworkspace-pages-state-cert-soon"),
        (Level::Fail, "azworkspace-pages-state-vm-down"),
        (Level::Ok, "azworkspace-pages-state-link-ok"),
        (Level::Warn, "azworkspace-pages-state-no-link"),
        (Level::Warn, "azworkspace-pages-state-paused"),
    ];
    assert_eq!(states, expected.iter().map(|(l, k)| (*l, (*k).to_string())).collect::<Vec<_>>());
}

#[test]
fn the_first_page_is_served_by_two_vms_and_has_four_versions_with_the_newest_live() {
    let ws = sample_with_pages();
    let page = &ws.pages.list[0];
    assert_eq!((page.name.as_str(), page.address.as_str(), page.vms.len()), ("Company site", "www.example.org", 2));
    assert_eq!(page.versions.len(), 4);
    assert_eq!(page.live.as_deref(), Some("v4"));
    assert!(page.versions.windows(2).all(|w| w[0].day < w[1].day), "the days go up");
}

#[test]
fn the_vm_rows_show_one_that_does_not_report() {
    let ws = sample_with_pages();
    let rows = ws.pages_vm_rows();
    assert_eq!(rows.iter().map(|r| r.level).collect::<Vec<_>>(), vec![Level::Ok, Level::Ok, Level::Fail]);
    assert_eq!(rows.iter().map(|r| r.pages).collect::<Vec<_>>(), vec![2, 1, 1]);
    assert!(rows.iter().all(|r| r.version.as_deref() == Some("azpageproxy 0.3.1")));
}

#[test]
fn two_link_pages_have_a_link_and_one_of_them_is_paused() {
    let ws = sample_with_pages();
    let links: Vec<(&str, bool)> = ws.pages.list.iter().filter(|p| p.link.is_some()).map(|p| (p.name.as_str(), p.paused)).collect();
    assert_eq!(links, vec![("Product launch", false), ("Old campaign", true)]);
    assert!(ws.pages.list.iter().filter_map(|p| p.link.as_ref()).all(|l| l.tail == "1111" && l.store == "view.example.org"));
}

#[test]
fn the_sample_holds_no_part_that_opens_a_page_and_no_word_for_a_secret() {
    let ws = sample_with_pages();
    let text = serde_json::to_string(&ws).expect("the file");
    assert!(!text.contains(SAMPLE_KEY) && !text.contains("#k="), "no key in the saved file");
    let lower = text.to_lowercase();
    assert!(!lower.contains("secret") && !lower.contains("password"), "the saved file has no word that stands for a secret");
}

#[test]
fn the_sample_survives_a_save_and_a_load() {
    let ws = sample_with_pages();
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("read again");
    assert_eq!(back, ws);
}

#[test]
fn the_sample_is_the_same_every_time() {
    assert_eq!(sample_with_pages(), sample_with_pages());
}

#[test]
fn healing_the_sample_changes_nothing() {
    let mut ws = sample_with_pages();
    let rev = ws.pages.rev;
    assert!(ws.heal_pages(&Limits::default()).is_empty());
    assert_eq!(ws.pages.rev, rev);
}
