use super::*;

#[test]
fn a_fault_costs_the_work_and_names_its_place() {
    let wall = Wall::new();
    let mut after = 0;
    hold("test", &wall, "one work", || panic!("as planned"));
    hold("test", &wall, "one work", || after += 1);
    assert_eq!(after, 1, "the thread and its wall go on");
    let fault = wall.hold(|| panic!("as planned")).expect_err("a panic");
    assert!(place(&fault).starts_with("fault_test.rs:"), "{}", place(&fault));
}
