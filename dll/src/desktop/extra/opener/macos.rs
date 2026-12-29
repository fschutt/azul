//! `NSWorkspace` opens a target as a double click in the Finder does. It may be asked from any thread.

use azul_core::opener::Target;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

pub(super) fn open(target: Target<'_>) -> bool {
    let (text, is_path) = match target {
        Target::Address(address) => (super::escaped(address), false),
        Target::Path(path) => (path.to_string(), true),
    };
    super::on_its_own_thread(move || {
        autoreleasepool(|_| {
            let place = NSString::from_str(&text);
            let url = if is_path {
                Some(NSURL::fileURLWithPath_isDirectory(
                    &place,
                    std::path::Path::new(&text).is_dir(),
                ))
            } else {
                NSURL::URLWithString(&place)
            };
            let opened = url.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
            if !opened {
                eprintln!("[azul][opener] no program of this Mac took it");
            }
            opened
        })
    })
}
