use super::*;

#[test]
fn only_a_hole_goes_in_by_itself_and_only_after_the_first_machine() {
    let hole = Weight::Security { holes: vec!["X".into()] };
    let azci = Policy::default_for(Kind::Azci);
    assert_eq!(begins(azci, &hole, First::IsThis), Begins::Now);
    assert_eq!(begins(azci, &hole, First::NotKnown), Begins::ForTheFirst);
    assert_eq!(begins(azci, &hole, First::WentBack), Begins::ForAPress);
    assert_eq!(begins(azci, &Weight::Ordinary, First::Good), Begins::ForAPress);
    assert_eq!(begins(Policy::AllByItself, &Weight::Ordinary, First::Good), Begins::Now);
    for kind in [Kind::Mail, Kind::Framework, Kind::Plugin, Kind::Theme, Kind::Runtime, Kind::System] {
        assert_eq!(begins(Policy::default_for(kind), &hole, First::Good), Begins::ForAPress, "{kind:?}");
    }
}
