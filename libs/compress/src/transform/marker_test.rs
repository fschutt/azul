use super::*;

#[cfg(unix)]
#[path = "../../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn the_marker_file_is_0600_in_folders_of_0700_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_marker_file_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let dir = base.join("markers").join("analysis");
            let input = b"a content of the analysis";
            let Entered::Clear(marker) = Marker::enter(&dir, input) else {
                panic!("the first entry is let in");
            };
            let file = dir.join(marker_name(input));
            assert_eq!(mode_bits(&file), 0o600, "the marker of the analysis");
            assert_eq!(mode_bits(&dir), 0o700, "the folder of the markers");
            assert_eq!(
                mode_bits(dir.parent().unwrap()),
                0o700,
                "the folder above it"
            );
            drop(marker);
            let stream = b"a stream of the decode";
            let Entered::Clear(decoding) = Marker::enter_decoding(&dir, stream) else {
                panic!("the first decode is let in");
            };
            assert_eq!(
                mode_bits(&dir.join(decoding_marker_name(stream))),
                0o600,
                "the marker of the decode"
            );
            drop(decoding);
        },
    );
}
