//! A set-up line of `azdrive cloud mail-server` in the types of the orders, as the app makes them.

use azlin_deliver::setup::SetUp;
use azworkspace_core::server_orders::drive::{Base64, Cluster, Drive, Key, Number, Root, SecretText, StorageText};

/// Where the copies go, and the key of the server. `None`: a part is longer than an order takes.
#[must_use]
pub fn orders_of(set_up: &SetUp) -> Option<(Drive, Key)> {
    let place = &set_up.drop.place;
    let number = |digits: String| Number::try_from(digits).ok();
    let drive = Drive {
        storage: StorageText::try_from(set_up.storage.clone()).ok()?,
        cluster: Cluster::try_from(place.anchors.cluster.clone()?).ok()?,
        root: Root::try_from(place.anchors.root.to_string()).ok()?,
        space: number(place.space.to_string())?,
        request: number(place.request.to_string())?,
        seal_to: Base64::try_from(set_up.drop.key_text()).ok()?,
    };
    let key = Key { account: number(set_up.account.to_string())?, member: number(set_up.member.to_string())?, key: SecretText::new(set_up.key.as_str().to_owned()) };
    Some((drive, key))
}
