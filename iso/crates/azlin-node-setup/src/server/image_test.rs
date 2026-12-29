//! What an image has to be. The order itself is in `server_test.rs`; here each case is one thing that is wrong.

use azlin_orders::Ended;
use azlin_proto::relkey::{fixture, Purpose};

use super::*;
use crate::{
    server::bed::{image, pack, signed, Bed, LONG, MIB},
    Done, No, Rest,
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
    bed.owned.work.borrow_mut().keys.clear();
    assert_eq!(refused(&bed, good, &packed), no(ImageNo::NoKey));
}

#[test]
fn a_test_image_is_never_a_release() {
    let (bed, packed) = (bed("image-test-key"), pack(&image()));
    assert_eq!(
        refused(
            &bed,
            signed(&bed.key, Channel::Release, here(), &packed),
            &packed
        ),
        no(ImageNo::ForTests)
    );
    let (release, public) = fixture(Purpose::Release, 3);
    bed.owned.work.borrow_mut().keys.push(public);
    assert_eq!(
        refused(
            &bed,
            signed(&release, Channel::Dev, here(), &packed),
            &packed
        ),
        no(ImageNo::ForTests)
    );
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
