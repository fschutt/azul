use super::numbered;

#[test]
fn a_taken_name_gets_a_number_before_its_ending() {
    assert_eq!(numbered("a/b/plan.txt", 1), "a/b/plan.txt");
    assert_eq!(numbered("a/b/plan.txt", 2), "a/b/plan (2).txt");
    assert_eq!(numbered("plan", 3), "plan (3)");
    assert_eq!(numbered("a.b/plan", 2), "a.b/plan (2)");
    assert_eq!(numbered(".profile", 2), ".profile (2)");
}
