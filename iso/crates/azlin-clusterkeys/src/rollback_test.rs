use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;

use super::*;

const V1: ClusterVersion = ClusterVersion::FIRST;
const V2: ClusterVersion = ClusterVersion::new(2);

fn release(reads_up_to: ClusterVersion) -> Release {
    Release {
        name: "2026.11.1".to_string(),
        reads_up_to,
    }
}

#[test]
fn a_server_goes_back_by_itself_only_before_the_version_was_raised() {
    let (old, middle) = (release(V1), release(V2));
    for who in [Who::Itself, Who::Operator] {
        assert_eq!(may_go_back(who, V1, V1, &old), Ok(WayBack::Open));
        // the version was raised, and the older release would not read its own disks: nobody goes back, not even the operator
        assert!(matches!(
            may_go_back(who, V2, V1, &old),
            Err(NoWay::CannotRead { .. })
        ));
    }
    assert_eq!(
        may_go_back(Who::Itself, V2, V1, &middle),
        Err(NoWay::Raised {
            installed: V1,
            now: V2
        })
    );
    assert_eq!(
        may_go_back(Who::Operator, V2, V1, &middle),
        Ok(WayBack::OpenButRaised)
    );
}

#[test]
fn a_release_does_not_start_in_a_cluster_that_it_cannot_read() {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 1_000);
    assert_eq!(may_start(&release(V1), &map), Ok(()));
    assert_eq!(may_start(&Release::this("now"), &map), Ok(()));
    map.cluster_version = 2;
    assert!(may_start(&release(V1), &map).is_err());
    assert_eq!(may_start(&release(V2), &map), Ok(()));
}
