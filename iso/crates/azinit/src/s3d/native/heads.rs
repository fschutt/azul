//! The head of a space: which files it has. `head_get`, `head_set` and `head_list`.

use azlin_wire::verbs::{HeadGet, HeadList, HeadSet};

use super::allowed::{About, Asked};

impl Asked for HeadGet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HeadSet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HeadList {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}
