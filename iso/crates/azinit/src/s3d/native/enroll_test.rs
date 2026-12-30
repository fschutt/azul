use azlin_keys::{member::KeyBundle, strong::StrongKeys};
use azlin_regbase::StrongColumns;
use azlin_seams::{DeviceId, Epoch, MemberId};
use azlin_teamlog::{NextMemberKeys, PublicKeys, Which, Wipe};

use super::*;

const ANNA: MemberId = MemberId::from_bytes([1; 16]);
const PHONE: DeviceId = DeviceId::from_bytes([2; 16]);

fn keys() -> PublicKeys {
    let seeds = KeyBundle::from_plaintext(&[7; 128]).unwrap();
    let public = StrongKeys::from_bundle(&seeds).unwrap().public().unwrap();
    PublicKeys::from_columns(StrongColumns::from_bytes(&public.to_bytes()).unwrap()).unwrap()
}

#[test]
fn the_message_for_a_removal_takes_devices_out_and_does_nothing_else() {
    let out = Op::DeviceRemove {
        which: Which::One { device: PHONE },
        wipe: Wipe::Keep,
    };
    let next_key = Op::MemberRekey {
        member: ANNA,
        keys: NextMemberKeys {
            epoch: Epoch::FIRST,
            keys: keys(),
        },
    };
    let lets_in = Op::DeviceAdd {
        member: ANNA,
        device: PHONE,
        keys: keys(),
        note: None,
    };
    assert!(takes_out_only(&[&out]));
    assert!(takes_out_only(&[&out, &next_key]));

    assert!(!takes_out_only(&[]));
    assert!(!takes_out_only(&[&next_key]));
    // The key would be there before the phone is out.
    assert!(!takes_out_only(&[&next_key, &out]));
    assert!(!takes_out_only(&[&out, &lets_in]));
    assert!(!takes_out_only(&[&out, &next_key, &lets_in]));
    assert!(!takes_out_only(&[&out, &out]));
}
