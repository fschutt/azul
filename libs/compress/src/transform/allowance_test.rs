use super::*;

const MIB: u64 = 1 << 20;

/// The largest file that is transformed, full of real pictures, stays within its allowance.
#[test]
fn a_file_full_of_real_pictures_fits() {
    // Pixels, scans, bytes: a phone photo, a progressive one, a poor one, a scanned page, a thumbnail.
    for (pixels, scans, len) in [
        (12_000_000, 1, 3 * MIB),
        (26_000_000, 12, 9 * MIB),
        (12_000_000, 10, 300_000),
        (8_700_000, 1, 100_000),
        (20_000, 1, 2048),
    ] {
        let mut file = Allowance::of_a_file();
        for picture in 0..64 * MIB / len {
            file.lepton(len, lepton_steps(pixels, scans, 40, 1000))
                .unwrap_or_else(|e| {
                    panic!("{pixels} pixels, {scans} scans, {len} bytes: picture {picture}: {e}")
                });
        }
    }
}

/// What a hostile one can still take: half a minute, not days.
#[test]
fn the_dearest_picture_costs_half_a_minute() {
    let mut scans = 1;
    while Allowance::of_a_file()
        .lepton(
            64 * MIB,
            lepton_steps(26_000_000, scans + 1, scans + 1, 1000),
        )
        .is_ok()
    {
        scans += 1;
    }
    let seconds = scans as f64 * 0.024;
    assert!(
        (10.0..40.0).contains(&seconds),
        "{scans} scans, {seconds} s at 24 ms each"
    );
}

/// The review of F-01: 396 KB with twenty million scans of a picture of 26 million pixels were days of
/// work for one core.
#[test]
fn a_picture_with_millions_of_scans_is_refused() {
    let steps = lepton_steps(26_000_000, 20_138_633, 20_138_633, 200 * MIB);
    let refused = Allowance::of_a_file().lepton(64 * MIB, steps);
    assert!(matches!(refused, Err(Error::Unsupported(_))), "{refused:?}");
}

/// Whatever the records say, one file costs no more than this: about four minutes at 6 ns.
#[test]
fn records_inside_records_do_not_add_without_end() {
    let mut file = Allowance::of_a_file();
    let mut paid = 0u64;
    // Pictures of a hundred bytes that stand for half a megabyte each.
    let steps = lepton_steps(26_000_000, 1, 5, 1000);
    while file.lepton(457_000, steps).is_ok() {
        paid += steps;
    }
    assert!(paid <= PER_FILE + MOST_ADDED, "{paid}");
    assert!(
        file.deflate(64 * MIB).is_err(),
        "nothing is left for the next record"
    );
}

#[test]
fn the_heaviest_real_deflate_streams_fit() {
    let mut file = Allowance::of_a_file();
    file.deflate(64 * MIB).unwrap();
    assert!(*file.left() > 265 * 64 * MIB);
}
