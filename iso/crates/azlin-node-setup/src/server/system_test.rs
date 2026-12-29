//! What goes to the kernel as bytes.

use super::{linux::VolumeRequest, *};
use crate::server::bed::Bed;

#[test]
fn the_name_of_a_volume_lies_where_the_kernel_reads_it() {
    let VolumeRequest(bytes) = VolumeRequest::of("vg0-root").unwrap();
    assert_eq!(bytes[..4], 4_u32.to_ne_bytes());
    assert_eq!(bytes[12..16], 312_u32.to_ne_bytes());
    assert_eq!(&bytes[48..57], b"vg0-root\0");
    assert_eq!(bytes.iter().filter(|byte| **byte != 0).count(), 1 + 2 + 8);
    for bad in ["", "a\0b", &"a".repeat(128)] {
        assert!(VolumeRequest::of(bad).is_err(), "{bad:?}");
    }
    assert!(VolumeRequest::of(&"a".repeat(127)).is_ok());
}

/// A name in `/dev` that somebody made lead to another disk.
#[test]
fn a_link_is_no_disk() {
    let bed = Bed::new("system-link");
    let (disk, link) = (bed.at("disk"), bed.at("link"));
    fs::write(&disk, "bytes").unwrap();
    std::os::unix::fs::symlink(&disk, &link).unwrap();
    assert!(Real.open(&disk).is_ok() && Real.open_alone(&disk).is_ok());
    assert!(Real.is_free(&disk).is_ok());
    assert!(Real.open(&link).is_err() && Real.open_alone(&link).is_err());
    assert!(Real.is_free(&link).is_err());
}
