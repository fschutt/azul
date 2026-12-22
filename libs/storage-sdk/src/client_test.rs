use std::path::Path;

use azul_css::AzString;

use super::{desk_of, is_here};
use crate::SyncErrorKind;

#[test]
fn a_link_from_somebody_signs_this_computer_in_nowhere() {
    for there in [
        r"\\evil\share",
        "//evil/share",
        r"\\?\UNC\evil\share",
        r"\\?\unc\evil\share",
        r"\/evil\share",
        r"\??\UNC\evil\share",
        r"\\?\GLOBALROOT\Device\Mup\evil\share",
        r"\\.\pipe\evil",
    ] {
        assert!(!is_here(Path::new(there)), "{there}");
        let link = AzString::from(format!("folder:{there}/l/abcdefghijkl#key"));
        assert_eq!(desk_of(&link, None).err().unwrap().kind, SyncErrorKind::Denied, "{there}");
        assert_eq!(desk_of(&link, Some(Path::new("/srv"))).err().unwrap().kind, SyncErrorKind::Denied);
        // The folder this client is connected to is another matter.
        assert_eq!(desk_of(&link, Some(Path::new(there))).err().map(|e| e.kind), Some(SyncErrorKind::NotFound));
    }
    for here in ["/srv/files", "/", r"C:\files", "c:/files", r"\\?\C:\files", r"\files", "relative", "relative/files"] {
        assert!(is_here(Path::new(here)), "{here}");
    }
}
