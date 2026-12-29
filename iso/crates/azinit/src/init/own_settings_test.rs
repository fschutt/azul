use super::*;

fn volume() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for slot in SLOTS {
        std::fs::create_dir_all(root.path().join(format!("azlin/slot-{slot}"))).unwrap();
    }
    root
}

fn put(root: &Path, name: &str, text: &str) {
    std::fs::write(root.join(name), text).unwrap();
}

fn text_of(root: &Path, slot: &str) -> Option<String> {
    look(root, slot).1.ok()
}

#[test]
fn the_old_release_starts_with_its_own_settings_after_an_update() {
    let root = volume();
    let root = root.path();
    put(root, INSTALLED, "installed = 1\n");
    assert_eq!(text_of(root, "a").as_deref(), Some("installed = 1\n"));

    // the update: the new release starts with what the old one has
    copy(root, "a", "b").unwrap();
    assert_eq!(text_of(root, "b").as_deref(), Some("installed = 1\n"));
    // the new release writes a name of its own, and a rollback does not see it
    let (own, _) = look(root, "b");
    assert_eq!(own, root.join("azlin/slot-b/node.toml"));
    std::fs::write(&own, "installed = 1\nnew = 2\n").unwrap();
    assert_eq!(text_of(root, "a").as_deref(), Some("installed = 1\n"));

    // the next update goes into slot a, and replaces what stood there
    copy(root, "b", "a").unwrap();
    assert_eq!(
        text_of(root, "a").as_deref(),
        Some("installed = 1\nnew = 2\n")
    );
}

#[test]
fn a_change_finds_the_files_of_the_other_releases() {
    let root = volume();
    let root = root.path();
    put(root, INSTALLED, "x = 1\n");
    let [a, b] = SLOTS.map(|slot| root.join(of_slot(slot)));
    assert_eq!(others(root, "a"), [a.clone(), b.clone()]);
    put(root, "azlin/slot-b/node.toml", "x = 1\n");
    assert_eq!(others(root, "b"), [a, root.join(INSTALLED)]);
}

#[test]
fn a_change_by_hand_in_the_file_that_does_not_count_is_said() {
    let root = volume();
    let root = root.path();
    put(root, INSTALLED, "gateway = 1\n");
    assert_eq!(passed_over(root, "a"), None, "it counts itself");
    copy(root, "a", "b").unwrap();
    assert_eq!(passed_over(root, "b"), None, "both say the same");
    put(root, INSTALLED, "gateway = 2\n");
    let said = passed_over(root, "b").unwrap();
    assert!(said.starts_with("azlin/slot-b/node.toml counts"), "{said}");
    assert!(said.contains("something else for gateway:"), "{said}");
    // a name that a person adds there does not count either
    put(root, INSTALLED, "gateway = 1\ndns = 3\n");
    let said = passed_over(root, "b").unwrap();
    assert!(said.contains("something else for dns:"), "{said}");
    put(root, INSTALLED, "gateway 1\n");
    let said = passed_over(root, "b").unwrap();
    assert!(said.contains("cannot be compared"), "{said}");
}

/// After an update the operator narrows the firewall. The old node.toml has no `[firewall]`, so only the one
/// that counts gets it, and the two differ from then on. Each boot blamed a person for that.
#[test]
fn a_change_of_the_store_that_only_one_file_can_take_is_no_change_by_hand() {
    use azlin_proto::node_toml::carry_over;
    let root = volume();
    let root = root.path();
    let before = "control_token = \"old\"\n";
    put(root, INSTALLED, before);
    copy(root, "a", "b").unwrap();
    let after = "control_token = \"new\"\n[firewall]\nadmin_from = [\"10.0.0.0/8\"]\n";
    put(root, "azlin/slot-b/node.toml", after);
    let installed = carry_over(before, before, after).unwrap();
    assert_eq!(installed.left_out, ["firewall"]);
    put(root, INSTALLED, &installed.text);
    assert_eq!(passed_over(root, "b"), None);
}

#[test]
fn a_volume_without_settings_gives_the_new_release_none() {
    let root = volume();
    let root = root.path();
    put(root, "azlin/slot-b/node.toml", "left_by = 1\n");
    copy(root, "a", "b").unwrap();
    assert_eq!(text_of(root, "b"), None);
    // an empty file is one that somebody still writes
    put(root, INSTALLED, "  \n");
    assert_eq!(text_of(root, "a"), None);
    copy(root, "a", "b").unwrap();

    // a folder in place of the file stops the update
    std::fs::remove_file(root.join(INSTALLED)).unwrap();
    std::fs::create_dir(root.join(INSTALLED)).unwrap();
    assert!(copy(root, "a", "b").is_err());
}
