use crate::error::TreeError;
use crate::limits::TreeLimits;
use crate::shape::Shape;
use crate::testkit::{company, g, m, DOCS, ENG, EVERYONE, SALES};

#[test]
fn a_group_needs_its_parent_and_a_new_id() {
    let mut shape = Shape::new();
    assert_eq!(
        shape.add_group(g(2), Some(g(1))),
        Err(TreeError::UnknownParent(g(1)))
    );
    shape.add_group(g(1), None).unwrap();
    assert_eq!(
        shape.add_group(g(1), None),
        Err(TreeError::DuplicateGroup(g(1)))
    );
    shape.add_group(g(2), Some(g(1))).unwrap();
    assert_eq!(shape.parent(&g(2)), Some(g(1)));
    assert_eq!(shape.children(&g(1)).collect::<Vec<_>>(), vec![g(2)]);
    assert_eq!(shape.len(), 2);
}

#[test]
fn the_path_up_starts_at_the_group() {
    let shape = company();
    assert_eq!(
        shape.path_up(&g(DOCS)).unwrap(),
        vec![g(DOCS), g(ENG), g(EVERYONE)]
    );
    assert_eq!(shape.depth_of(&g(DOCS)).unwrap(), 2);
    assert_eq!(shape.depth_of(&g(EVERYONE)).unwrap(), 0);
    assert_eq!(shape.path_up(&g(99)), Err(TreeError::UnknownGroup(g(99))));
}

#[test]
fn the_depth_cap_is_sixteen() {
    let mut shape = Shape::new();
    shape.add_group(g(0), None).unwrap();
    for n in 1..=16u8 {
        shape.add_group(g(n), Some(g(n - 1))).unwrap();
    }
    assert_eq!(shape.depth_of(&g(16)).unwrap(), 16);
    let err = shape.add_group(g(17), Some(g(16))).unwrap_err();
    assert_eq!(
        err,
        TreeError::TooDeep {
            group: g(17),
            depth: 17,
            max: 16
        }
    );
}

#[test]
fn a_limit_above_the_cap_does_not_raise_it() {
    let limits = TreeLimits {
        max_depth: 100,
        ..TreeLimits::default()
    };
    let mut shape = Shape::with_limits(limits);
    shape.add_group(g(0), None).unwrap();
    for n in 1..=16u8 {
        shape.add_group(g(n), Some(g(n - 1))).unwrap();
    }
    assert!(shape.add_group(g(17), Some(g(16))).is_err());
}

#[test]
fn members_are_counted_and_capped() {
    let limits = TreeLimits {
        max_members_per_group: 2,
        ..TreeLimits::default()
    };
    let mut shape = Shape::with_limits(limits);
    shape.add_group(g(1), None).unwrap();
    assert_eq!(shape.add_member(&g(1), m(1)), Ok(true));
    assert_eq!(shape.add_member(&g(1), m(1)), Ok(false));
    assert_eq!(shape.add_member(&g(1), m(2)), Ok(true));
    let err = shape.add_member(&g(1), m(3)).unwrap_err();
    assert_eq!(
        err,
        TreeError::TooMany {
            what: "members-per-group",
            len: 3,
            max: 2
        }
    );
    assert_eq!(
        shape.add_member(&g(9), m(3)),
        Err(TreeError::UnknownGroup(g(9)))
    );
    assert_eq!(shape.remove_member(&g(1), &m(2)), Ok(true));
    assert_eq!(shape.remove_member(&g(1), &m(2)), Ok(false));
}

#[test]
fn the_group_count_is_capped() {
    let limits = TreeLimits {
        max_groups: 2,
        ..TreeLimits::default()
    };
    let mut shape = Shape::with_limits(limits);
    shape.add_group(g(1), None).unwrap();
    shape.add_group(g(2), None).unwrap();
    let err = shape.add_group(g(3), None).unwrap_err();
    assert_eq!(err.code(), "tree-too-many");
}

#[test]
fn a_group_with_children_stays_until_they_go() {
    let mut shape = company();
    assert_eq!(
        shape.remove_group(&g(ENG)),
        Err(TreeError::HasChildren(g(ENG)))
    );
    shape.remove_group(&g(DOCS)).unwrap();
    shape.remove_group(&g(ENG)).unwrap();
    assert!(!shape.contains(&g(ENG)));
    assert_eq!(
        shape.children(&g(EVERYONE)).collect::<Vec<_>>(),
        vec![g(SALES)]
    );
    assert_eq!(
        shape.remove_group(&g(ENG)),
        Err(TreeError::UnknownGroup(g(ENG)))
    );
}

#[test]
fn a_move_keeps_the_subtree_and_refuses_a_cycle() {
    let mut shape = company();
    assert_eq!(
        shape.move_group(&g(ENG), Some(g(DOCS))),
        Err(TreeError::Cycle(g(ENG)))
    );
    assert_eq!(
        shape.move_group(&g(ENG), Some(g(ENG))),
        Err(TreeError::Cycle(g(ENG)))
    );
    assert_eq!(
        shape.move_group(&g(ENG), Some(g(77))),
        Err(TreeError::UnknownParent(g(77)))
    );
    shape.move_group(&g(DOCS), Some(g(SALES))).unwrap();
    assert_eq!(shape.parent(&g(DOCS)), Some(g(SALES)));
    assert_eq!(shape.children(&g(ENG)).count(), 0);
    assert_eq!(
        shape.path_up(&g(DOCS)).unwrap(),
        vec![g(DOCS), g(SALES), g(EVERYONE)]
    );
    shape.move_group(&g(DOCS), None).unwrap();
    assert_eq!(shape.parent(&g(DOCS)), None);
}

#[test]
fn a_move_counts_the_height_of_the_subtree() {
    let mut shape = Shape::new();
    shape.add_group(g(0), None).unwrap();
    for n in 1..=15u8 {
        shape.add_group(g(n), Some(g(n - 1))).unwrap();
    }
    shape.add_group(g(100), None).unwrap();
    shape.add_group(g(101), Some(g(100))).unwrap();
    // 100 and 101 under the group at depth 15: 101 would be at depth 17
    let err = shape.move_group(&g(100), Some(g(15))).unwrap_err();
    assert!(matches!(err, TreeError::TooDeep { .. }), "{err:?}");
    // one level only: depth 16, fine
    shape.move_group(&g(101), Some(g(15))).unwrap();
}

#[test]
fn rows_in_any_order_make_the_same_shape() {
    let groups = [(g(3), Some(g(2))), (g(1), None), (g(2), Some(g(1)))];
    let members = [(g(3), m(1)), (g(1), m(2))];
    let shape = Shape::from_rows(&groups, &members, TreeLimits::default()).unwrap();
    assert_eq!(shape.path_up(&g(3)).unwrap(), vec![g(3), g(2), g(1)]);
    assert!(shape.members(&g(3)).unwrap().contains(&m(1)));
    assert!(shape.members(&g(1)).unwrap().contains(&m(2)));
}

#[test]
fn bad_rows_are_errors() {
    let limits = TreeLimits::default;
    let orphan = [(g(2), Some(g(1)))];
    assert_eq!(
        Shape::from_rows(&orphan, &[], limits()),
        Err(TreeError::UnknownParent(g(1)))
    );
    let cycle = [(g(1), Some(g(2))), (g(2), Some(g(1)))];
    assert!(matches!(
        Shape::from_rows(&cycle, &[], limits()),
        Err(TreeError::Cycle(_))
    ));
    let twice = [(g(1), None), (g(1), None)];
    assert_eq!(
        Shape::from_rows(&twice, &[], limits()),
        Err(TreeError::DuplicateGroup(g(1)))
    );
    let stray = [(g(1), None)];
    assert_eq!(
        Shape::from_rows(&stray, &[(g(9), m(1))], limits()),
        Err(TreeError::UnknownGroup(g(9)))
    );
    let own_parent = [(g(1), Some(g(1)))];
    assert!(matches!(
        Shape::from_rows(&own_parent, &[], limits()),
        Err(TreeError::Cycle(_))
    ));
}

#[test]
fn a_chain_over_the_cap_is_too_deep_in_rows() {
    let mut rows = vec![(g(0), None)];
    for n in 1..=17u8 {
        rows.push((g(n), Some(g(n - 1))));
    }
    let err = Shape::from_rows(&rows, &[], TreeLimits::default()).unwrap_err();
    assert!(matches!(err, TreeError::TooDeep { .. }), "{err:?}");
}
