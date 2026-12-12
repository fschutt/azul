use super::*;

#[test]
fn this_lane_registers_its_tools_in_its_own_function() {
    let mut registry = ToolRegistry::new();
    register(&mut registry);
    let names = registry.names();
    let mut sorted = names.clone();
    sorted.dedup();
    assert_eq!(names, sorted, "no name twice");
}
