//! The in-memory directory: nesting, Everyone, the feed, the caps and a loop in the tree.

use super::*;

fn person(id: &str, role: Role) -> Member {
    Member {
        id: id.to_string(),
        display_name: id.to_string(),
        role,
        kind: MemberKind::Person,
        managed: Some(true),
        active: true,
        devices: Vec::new(),
    }
}

fn group(id: &str, parent: Option<&str>, kind: GroupKind) -> Group {
    Group {
        id: id.to_string(),
        parent: parent.map(str::to_string),
        name: id.to_string(),
        kind,
        archived: false,
    }
}

fn pair(group: &str, member: &str) -> (GroupId, MemberId) {
    (group.to_string(), member.to_string())
}

/// everyone; eng (department) > docs (team) > rel (project); sales (department).
fn tree() -> Vec<Group> {
    vec![
        group("all", None, GroupKind::Everyone),
        group("eng", None, GroupKind::Department),
        group("docs", Some("eng"), GroupKind::Team),
        group("rel", Some("docs"), GroupKind::Project),
        group("sales", None, GroupKind::Department),
    ]
}

fn people() -> Vec<Member> {
    vec![
        person("anna", Role::Owner),
        person("ben", Role::Member),
        person("clara", Role::Member),
        person("emil", Role::Guest),
    ]
}

fn sample() -> ListDirectory {
    ListDirectory::new(
        people(),
        tree(),
        vec![pair("eng", "anna"), pair("docs", "ben"), pair("rel", "clara"), pair("rel", "emil")],
    )
    .unwrap()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn nothing_in_it_is_version_zero_and_the_feed_is_empty() {
    let directory = ListDirectory::new(Vec::new(), Vec::new(), Vec::new()).unwrap();
    assert_eq!(directory.version(), 0);
    assert_eq!(directory.changes_since(0), Some(Vec::new()));
    assert_eq!(directory.changes_since(1), None);
}

#[test]
fn something_in_it_is_version_one() {
    assert_eq!(sample().version(), 1);
}

#[test]
fn a_group_expands_to_its_members_and_those_of_every_subgroup() {
    let directory = sample();
    assert_eq!(directory.expand("eng"), ids(&["anna", "ben", "clara", "emil"]));
    assert_eq!(directory.expand("docs"), ids(&["ben", "clara", "emil"]));
    assert_eq!(directory.expand("rel"), ids(&["clara", "emil"]));
    assert_eq!(directory.expand("sales"), Vec::<String>::new());
    assert_eq!(directory.expand("nothing"), Vec::<String>::new());
}

#[test]
fn a_member_is_in_the_groups_above_the_ones_it_was_put_in() {
    let directory = sample();
    assert_eq!(directory.groups_of("clara"), ids(&["all", "docs", "eng", "rel"]));
    assert!(directory.is_member("clara", "eng"));
    assert!(!directory.is_member("anna", "docs"));
    assert!(!directory.is_member("clara", "sales"));
}

#[test]
fn everyone_holds_active_people_who_are_not_guests_and_no_app() {
    let mut members = people();
    let mut app = person("ci", Role::Member);
    app.kind = MemberKind::App;
    members.push(app);
    let mut gone = person("dora", Role::Member);
    gone.active = false;
    members.push(gone);
    let directory = ListDirectory::new(members, tree(), Vec::new()).unwrap();
    assert_eq!(directory.expand("all"), ids(&["anna", "ben", "clara"]));
    assert_eq!(directory.groups_of("ben"), ids(&["all"]));
    assert!(directory.groups_of("emil").is_empty());
    assert!(directory.groups_of("ci").is_empty());
    assert!(directory.groups_of("dora").is_empty());
}

#[test]
fn a_member_that_is_not_active_is_in_no_expansion() {
    let mut members = people();
    members[1].active = false;
    let directory = ListDirectory::new(
        members,
        tree(),
        vec![pair("docs", "ben"), pair("docs", "clara")],
    )
    .unwrap();
    assert_eq!(directory.expand("docs"), ids(&["clara"]));
    assert!(!directory.is_member("ben", "docs"));
}

#[test]
fn a_pair_that_names_an_unknown_group_or_member_is_left_out() {
    let directory = ListDirectory::new(
        people(),
        tree(),
        vec![pair("nowhere", "anna"), pair("eng", "nobody"), pair("eng", "ben")],
    )
    .unwrap();
    assert_eq!(directory.expand("eng"), ids(&["ben"]));
}

#[test]
fn an_archived_group_is_listed_and_still_expands() {
    let mut groups = tree();
    groups[4].archived = true;
    let directory = ListDirectory::new(people(), groups, vec![pair("sales", "ben")]).unwrap();
    assert!(directory.group("sales").unwrap().archived);
    assert_eq!(directory.expand("sales"), ids(&["ben"]));
}

#[test]
fn a_loop_in_the_tree_is_cut_and_nothing_hangs() {
    let groups = vec![
        group("a", Some("b"), GroupKind::Team),
        group("b", Some("a"), GroupKind::Team),
        group("self", Some("self"), GroupKind::Team),
    ];
    let directory = ListDirectory::new(
        people(),
        groups,
        vec![pair("a", "anna"), pair("b", "ben"), pair("self", "clara")],
    )
    .unwrap();
    assert_eq!(directory.expand("a"), ids(&["anna", "ben"]));
    assert_eq!(directory.expand("self"), ids(&["clara"]));
    assert!(directory.groups_of("anna").contains(&"a".to_string()));
    assert!(directory.groups_of("clara").contains(&"self".to_string()));
}

#[test]
fn a_chain_deeper_than_the_cap_is_cut_and_still_answers() {
    let depth = MAX_DEPTH + 10;
    let mut groups = vec![group("g0", None, GroupKind::Team)];
    for i in 1..=depth {
        groups.push(group(&format!("g{i}"), Some(&format!("g{}", i - 1)), GroupKind::Team));
    }
    let leaf = format!("g{depth}");
    let directory = ListDirectory::new(people(), groups, vec![(leaf.clone(), "anna".to_string())]).unwrap();
    assert_eq!(directory.expand(&leaf), ids(&["anna"]));
    let above = directory.groups_of("anna");
    assert!(above.len() <= MAX_DEPTH + 1);
    assert!(above.contains(&leaf));
}

#[test]
fn the_flat_set_walked_down_and_the_set_built_up_are_the_same_for_every_group() {
    let directory = sample();
    let built = directory.all_sets();
    for group in directory.groups() {
        let walked: BTreeSet<MemberId> = directory.expand(&group.id).into_iter().collect();
        assert_eq!(built.get(&group.id), Some(&walked), "group {}", group.id);
    }
}

#[test]
fn adding_a_member_names_the_group_and_the_groups_above_it() {
    let mut directory = sample();
    let mut with_dora = people();
    with_dora.push(person("dora", Role::Member));
    let version = directory
        .update(
            with_dora,
            tree(),
            vec![
                pair("eng", "anna"),
                pair("docs", "ben"),
                pair("rel", "clara"),
                pair("rel", "emil"),
                pair("docs", "dora"),
            ],
        )
        .unwrap();
    assert_eq!(version, 2);
    let changes = directory.changes_since(1).unwrap();
    assert!(changes.contains(&Change::MemberChanged("dora".to_string())));
    assert!(changes.contains(&Change::MembersOf("docs".to_string())));
    assert!(changes.contains(&Change::MembersOf("eng".to_string())));
    assert!(changes.contains(&Change::MembersOf("all".to_string())));
    assert!(!changes.contains(&Change::MembersOf("rel".to_string())));
    assert!(!changes.contains(&Change::MembersOf("sales".to_string())));
}

#[test]
fn moving_a_group_changes_the_members_of_both_sides() {
    let mut directory = sample();
    let mut moved = tree();
    moved[2].parent = Some("sales".to_string());
    directory
        .update(
            people(),
            moved,
            vec![pair("eng", "anna"), pair("docs", "ben"), pair("rel", "clara"), pair("rel", "emil")],
        )
        .unwrap();
    let changes = directory.changes_since(1).unwrap();
    assert!(changes.contains(&Change::GroupChanged("docs".to_string())));
    assert!(changes.contains(&Change::MembersOf("eng".to_string())));
    assert!(changes.contains(&Change::MembersOf("sales".to_string())));
    assert!(!changes.contains(&Change::MembersOf("docs".to_string())));
    assert_eq!(directory.expand("sales"), ids(&["ben", "clara", "emil"]));
}

#[test]
fn an_update_that_changes_nothing_keeps_the_version() {
    let mut directory = sample();
    let version = directory
        .update(
            people(),
            tree(),
            vec![pair("eng", "anna"), pair("docs", "ben"), pair("rel", "clara"), pair("rel", "emil")],
        )
        .unwrap();
    assert_eq!(version, 1);
    assert_eq!(directory.version(), 1);
}

#[test]
fn the_feed_answers_from_now_and_refuses_the_future() {
    let directory = sample();
    assert_eq!(directory.changes_since(1), Some(Vec::new()));
    assert_eq!(directory.changes_since(2), None);
}

#[test]
fn the_feed_forgets_old_updates_and_says_so() {
    let mut directory = ListDirectory::default();
    for i in 0..(MAX_CHANGE_STEPS + 5) {
        let members = vec![person(&format!("m{i}"), Role::Member)];
        directory.update(members, Vec::new(), Vec::new()).unwrap();
    }
    let now = directory.version();
    assert_eq!(now, (MAX_CHANGE_STEPS + 5) as u64);
    assert_eq!(directory.changes_since(0), None);
    assert!(directory.changes_since(now - 1).unwrap().len() >= 1);
    assert!(directory.changes_since(now - MAX_CHANGE_STEPS as u64).is_some());
}

#[test]
fn too_many_members_is_an_error_and_changes_nothing() {
    let mut directory = sample();
    let many: Vec<Member> = (0..=MAX_MEMBERS).map(|i| person(&format!("m{i}"), Role::Member)).collect();
    let error = directory.update(many, Vec::new(), Vec::new()).unwrap_err();
    assert_eq!(error, DirectoryError::TooMany { what: "members", max: MAX_MEMBERS });
    assert_eq!(directory.version(), 1);
    assert_eq!(directory.members().len(), 4);
}

#[test]
fn too_many_groups_is_an_error() {
    let many: Vec<Group> =
        (0..=MAX_GROUPS).map(|i| group(&format!("g{i}"), None, GroupKind::Team)).collect();
    let error = ListDirectory::new(Vec::new(), many, Vec::new()).unwrap_err();
    assert_eq!(error, DirectoryError::TooMany { what: "groups", max: MAX_GROUPS });
}

#[test]
fn members_and_groups_come_back_sorted_by_id() {
    let directory = sample();
    let member_ids: Vec<String> = directory.members().into_iter().map(|m| m.id).collect();
    assert_eq!(member_ids, ids(&["anna", "ben", "clara", "emil"]));
    let group_ids: Vec<String> = directory.groups().into_iter().map(|g| g.id).collect();
    assert_eq!(group_ids, ids(&["all", "docs", "eng", "rel", "sales"]));
}

// ---- guests that stay in the groups they were put into ----

fn staying() -> ListDirectory {
    ListDirectory::new_with(
        people(),
        tree(),
        vec![pair("eng", "anna"), pair("docs", "ben"), pair("rel", "clara"), pair("rel", "emil")],
        true,
    )
    .unwrap()
}

#[test]
fn a_guest_that_stays_is_only_in_the_group_it_was_put_into() {
    let directory = staying();
    assert!(directory.guests_stay());
    assert_eq!(directory.groups_of("emil"), ids(&["rel"]));
    assert!(directory.is_member("emil", "rel"));
    assert!(!directory.is_member("emil", "docs"));
    assert!(!directory.is_member("emil", "eng"));
    // the others still climb
    assert_eq!(directory.groups_of("clara"), ids(&["all", "docs", "eng", "rel"]));
}

#[test]
fn a_group_expands_without_the_guests_of_the_groups_below_it() {
    let directory = staying();
    assert_eq!(directory.expand("rel"), ids(&["clara", "emil"]));
    assert_eq!(directory.expand("docs"), ids(&["ben", "clara"]));
    assert_eq!(directory.expand("eng"), ids(&["anna", "ben", "clara"]));
}

#[test]
fn a_guest_put_straight_into_a_higher_group_is_in_it_whatever_the_choice() {
    let pairs = vec![pair("docs", "emil"), pair("rel", "clara")];
    let staying = ListDirectory::new_with(people(), tree(), pairs.clone(), true).unwrap();
    let climbing = ListDirectory::new_with(people(), tree(), pairs, false).unwrap();
    assert_eq!(staying.expand("docs"), ids(&["clara", "emil"]));
    assert_eq!(climbing.expand("docs"), ids(&["clara", "emil"]));
    assert_eq!(staying.groups_of("emil"), ids(&["docs"]));
    assert_eq!(climbing.groups_of("emil"), ids(&["docs", "eng"]));
}

#[test]
fn the_default_is_that_membership_goes_up_for_a_guest_too() {
    let directory = sample();
    assert!(!directory.guests_stay());
    assert_eq!(directory.groups_of("emil"), ids(&["docs", "eng", "rel"]));
    assert_eq!(directory.expand("eng"), ids(&["anna", "ben", "clara", "emil"]));
}

#[test]
fn the_two_ways_to_count_agree_when_guests_stay() {
    let directory = staying();
    let sets = directory.all_sets();
    for group in directory.groups() {
        let walked: BTreeSet<MemberId> = directory.expand(&group.id).into_iter().collect();
        assert_eq!(sets.get(&group.id), Some(&walked), "{}", group.id);
    }
}

#[test]
fn turning_the_choice_on_changes_the_version_and_names_the_groups_that_lose_the_guest() {
    let mut directory = sample();
    assert_eq!(directory.version(), 1);
    let version = directory
        .update_with(
            people(),
            tree(),
            vec![pair("eng", "anna"), pair("docs", "ben"), pair("rel", "clara"), pair("rel", "emil")],
            true,
        )
        .unwrap();
    assert_eq!(version, 2);
    assert!(directory.guests_stay());
    let changes = directory.changes_since(1).expect("a feed");
    assert!(changes.contains(&Change::MembersOf("docs".to_string())));
    assert!(changes.contains(&Change::MembersOf("eng".to_string())));
    assert!(!changes.contains(&Change::MembersOf("rel".to_string())), "the guest is still in the project");
}

#[test]
fn turning_the_choice_on_with_no_guest_below_changes_nothing_but_the_choice() {
    let mut directory = ListDirectory::new(people(), tree(), vec![pair("docs", "ben"), pair("rel", "clara")]).unwrap();
    let version = directory.version();
    let same = directory.update_with(people(), tree(), vec![pair("docs", "ben"), pair("rel", "clara")], true).unwrap();
    assert_eq!(same, version);
    assert!(directory.guests_stay());
    // and a plain update keeps the choice
    directory.update(people(), tree(), vec![pair("docs", "ben")]).unwrap();
    assert!(directory.guests_stay());
}
