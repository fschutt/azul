use super::*;

#[test]
fn nothing_follows_by_itself() {
    assert_eq!(stand(Follows::default(), "a", [("1", "a", true)]), Stand::Trusted);
}

#[test]
fn switched_on_it_holds_back_the_server_of_a_critical_alert_only() {
    let open = [("1", "a", false), ("2", "b", true)];
    assert_eq!(stand(Follows::HoldBack, "a", open), Stand::Trusted);
    assert_eq!(stand(Follows::HoldBack, "b", open), Stand::HeldBack { alert: "2".into() });
}
