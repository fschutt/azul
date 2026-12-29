//! What an image has to be. The order itself is in `server_test.rs`; here each case is one thing that is wrong.

use azlin_orders::Ended;
use azlin_proto::{
    profile::CpuLevel,
    relkey::{fixture, Purpose},
};

use super::*;
use crate::{
    server::bed::{image, pack, signed, signed_as, Bed, LONG, MIB},
    Done, No, Problem, Rest,
};

fn here() -> Arch {
    Arch::of_this_build().unwrap()
}

/// The answer to an order with this list and this file, for a disk that nothing may be written to.
fn refused(bed: &Bed, list: SignedImage, packed: &[u8]) -> Ended<Done, No> {
    let ended = bed.write_with(&bed.id("S1"), Rest::Unused, list, packed);
    bed.is_untouched("sda", &vec![0; 2 << 20]);
    assert!(
        bed.kernel.calls.borrow().is_empty(),
        "the disk was not even opened"
    );
    ended
}

fn no(why: ImageNo) -> Ended<Done, No> {
    Ended::No(No::Image(why))
}

fn bed(name: &str) -> Bed {
    let bed = Bed::new(name);
    bed.disk("sda", 8, "S1", LONG);
    bed
}

#[test]
fn only_the_release_can_sign_an_image() {
    let (bed, packed) = (bed("image-signature"), pack(&image()));
    let good = bed.signed(&packed);
    let (other, _) = fixture(Purpose::Test, 2);
    assert_eq!(
        refused(&bed, signed(&other, Channel::Dev, here(), &packed), &packed),
        no(ImageNo::NotSigned)
    );
    for signature in [
        String::new(),
        "azlin-image-v1".into(),
        good.signature.replace(' ', ""),
    ] {
        assert_eq!(
            refused(
                &bed,
                SignedImage {
                    signature,
                    ..good.clone()
                },
                &packed
            ),
            no(ImageNo::NotSigned)
        );
    }
    // one word of the list is another one
    let manifest = good.manifest.replace("v1.2.0", "v1.2.1");
    assert_eq!(
        refused(
            &bed,
            SignedImage {
                manifest,
                ..good.clone()
            },
            &packed
        ),
        no(ImageNo::NotSigned)
    );
    bed.owned.work.borrow_mut().trust = Trust::Trial(vec![]);
    assert_eq!(refused(&bed, good, &packed), no(ImageNo::NoKey));
}

/// An image for tests has never been through a release, and what a trial writes must not be taken for one.
#[test]
fn a_release_and_a_trial_take_their_own_images_only() {
    let (bed, packed) = (bed("image-test-key"), pack(&image()));
    let (release, public) = fixture(Purpose::Release, 3);
    let (_, test_public) = fixture(Purpose::Test, 1);
    // both keys are in the list, so it is not for the signature that an image is refused
    let keys = vec![public, test_public];
    for (trust, key, channel) in [
        (Trust::Release(keys.clone()), &release, Channel::Release),
        (Trust::Trial(keys.clone()), &bed.key, Channel::Dev),
    ] {
        assert!(
            list(&signed(key, channel, here(), &packed), &trust).is_ok(),
            "{trust:?}"
        );
    }
    for (trust, key, channel) in [
        (Trust::Release(keys.clone()), &bed.key, Channel::Dev),
        (Trust::Release(keys.clone()), &bed.key, Channel::Release),
        (Trust::Release(keys.clone()), &release, Channel::Dev),
        (Trust::Trial(keys.clone()), &release, Channel::Release),
        (Trust::Trial(keys.clone()), &release, Channel::Dev),
        (Trust::Trial(keys), &bed.key, Channel::Release),
    ] {
        bed.owned.work.borrow_mut().trust = trust;
        assert_eq!(
            refused(&bed, signed(key, channel, here(), &packed), &packed),
            no(ImageNo::ForTests),
            "{channel:?}"
        );
    }
}

#[test]
fn one_changed_bit_is_another_file() {
    let (bed, packed) = (bed("image-bit"), pack(&image()));
    let mut changed = packed.clone();
    let middle = changed.len() / 2;
    changed[middle] ^= 1;
    assert_eq!(
        refused(&bed, bed.signed(&packed), &changed),
        no(ImageNo::OtherFile)
    );
    assert_eq!(
        refused(&bed, bed.signed(&packed), &packed[..packed.len() - 1]),
        no(ImageNo::OtherFile)
    );
}

#[test]
fn an_image_for_another_processor_is_refused() {
    let (bed, packed) = (bed("image-processor"), pack(&image()));
    let other = Arch::ALL.into_iter().find(|arch| *arch != here()).unwrap();
    assert_eq!(
        refused(
            &bed,
            signed(&bed.key, Channel::Dev, other, &packed),
            &packed
        ),
        no(ImageNo::OtherProcessor)
    );
}

#[test]
fn what_does_not_unpack_to_a_disk_is_refused() {
    let bed = bed("image-unpack");
    let packed = pack(&image());
    let cut = &packed[..packed.len() - 100];
    assert_eq!(
        refused(&bed, bed.signed(cut), cut),
        no(ImageNo::DoesNotUnpack)
    );
    let mut no_table = image();
    no_table[512] = 0;
    for image in [
        no_table,
        vec![0; 1000],
        image()[..MIB as usize + 1].to_vec(),
    ] {
        let packed = pack(&image);
        assert_eq!(
            refused(&bed, bed.signed(&packed), &packed),
            no(ImageNo::NoTable)
        );
    }
}

/// Found out now, and not when the old content of the disk is gone.
#[test]
fn an_image_without_a_place_for_the_settings_is_refused() {
    let bed = bed("image-no-place");
    let boot = 2 * MIB as usize;
    // the file system is another one, and a cluster of the settings leads nowhere
    let changes: [(usize, u8); 2] = [(boot + 82, b'X'), (boot + 32 * 512 + 13 * 4, 0)];
    for (at, byte) in changes {
        let mut image = image();
        image[at] = byte;
        let packed = pack(&image);
        assert_eq!(
            refused(&bed, bed.signed(&packed), &packed),
            no(ImageNo::NoPlaceForSettings),
            "{at}"
        );
    }
}

#[test]
fn an_image_for_newer_processors_is_refused() {
    let (bed, packed) = (bed("image-level"), pack(&image()));
    let level = match here() {
        Arch::X86 => CpuLevel::V4,
        Arch::Arm64 => CpuLevel::V90,
    };
    let list = signed_as(&bed.key, Channel::Dev, here(), level, &packed);
    assert_eq!(
        refused(&bed, list, &packed),
        Ended::No(No::Server(vec![Problem::Image(ImageNo::OlderProcessor)]))
    );
}

/// The set-up program looks for files in an image that it cannot jump around in.
#[test]
fn a_packed_image_gives_the_same_bytes_as_an_open_disk() {
    let bed = Bed::new("image-packed");
    let image = image();
    let file = bed.owned.attachment(&pack(&image));
    let packed = Packed::new(&file);
    let places = [
        (4 * MIB + 5, 7),
        (0, 512),
        (MIB - 3, MIB + 9),
        (5 * MIB - 1, 1),
    ];
    for (at, length) in places {
        let (from, to) = (at as usize, (at + length) as usize);
        assert!(
            packed.bytes_at(at, length).unwrap() == image[from..to],
            "{at}"
        );
    }
    for (at, length) in [(5 * MIB - 1, 2), (5 * MIB, 1), (u64::MAX - 1, 1)] {
        assert!(packed.bytes_at(at, length).is_err(), "{at}");
    }
}
