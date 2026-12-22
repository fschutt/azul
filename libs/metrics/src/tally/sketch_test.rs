use super::{
    dice::Dice,
    sketch::{mark, Mark, Sketch, HIGHEST, REGISTERS},
};

fn of(dice: &mut Dice, count: usize) -> Sketch {
    let mut out = Sketch::default();
    for _ in 0..count {
        out.raise(mark(dice.next()));
    }
    out
}

#[test]
fn a_hash_gives_its_register_and_the_length_of_its_run() {
    assert_eq!(mark(0), Mark { register: 0, height: HIGHEST });
    assert_eq!(mark(u64::MAX), Mark { register: 4095, height: 1 });
    assert_eq!(mark(1 << 51), Mark { register: 0, height: 1 });
    assert_eq!(mark(1), Mark { register: 0, height: 52 });
    assert_eq!(mark(5 << 52 | 1 << 40), Mark { register: 5, height: 12 });
}

#[test]
fn the_estimate_is_within_five_percent_from_one_visitor_to_a_million() {
    assert_eq!(Sketch::default().estimate(), 0);
    let mut dice = Dice(7);
    for count in [1usize, 2, 5, 20, 100, 1_000, 3_000, 10_000, 20_000, 100_000, 1_000_000] {
        let estimate = of(&mut dice, count).estimate();
        // Three standard errors, and one for the rounding of small numbers.
        assert!(estimate.abs_diff(count as u64) <= 1 + count as u64 / 20, "{estimate} for {count}");
    }
}

/// The error the pages name: 40 sketches of 5,000 visitors, the root of the mean of the squares.
#[test]
fn the_error_is_about_two_percent() {
    let mut dice = Dice(99);
    let squares: f64 = (0..40).map(|_| (of(&mut dice, 5_000).estimate() as f64 / 5_000.0 - 1.0).powi(2)).sum();
    let error = (squares / 40.0).sqrt();
    assert!((0.008..0.023).contains(&error), "{error}");
}

#[test]
fn the_same_visitor_counts_once_on_two_servers_too() {
    let mut dice = Dice(3);
    let hashes: Vec<u64> = (0..6_000).map(|_| dice.next()).collect();
    let of = |part: &[u64]| {
        let mut out = Sketch::default();
        for hash in part {
            out.raise(mark(*hash));
            assert!(!out.raise(mark(*hash)));
        }
        out
    };
    let (one, two, whole) = (of(&hashes[..4_000]), of(&hashes[2_000..]), of(&hashes));
    let mut union = one.clone();
    assert!(union.join(&two));
    assert_eq!(union, whole);
    assert!(!union.join(&two) && !union.join(&one));
    let mut other = two;
    other.join(&one);
    assert_eq!(other, union);
}

#[test]
fn a_sketch_comes_back_from_its_bytes_and_few_visitors_take_few_bytes() {
    let mut dice = Dice(11);
    for (count, most) in [(0usize, 1usize), (1, 4), (100, 400), (1_000, 3_073), (50_000, 3_073)] {
        let sketch = of(&mut dice, count);
        let bytes = sketch.to_bytes();
        assert!(bytes.len() <= most, "{count} visitors take {} bytes", bytes.len());
        assert_eq!(Sketch::of_bytes(&bytes), Some(sketch), "{count}");
    }
    let mut highest = Sketch::default();
    (0..u16::try_from(REGISTERS).unwrap()).for_each(|register| assert!(highest.raise(Mark { register, height: HIGHEST })));
    assert_eq!(Sketch::of_bytes(&highest.to_bytes()), Some(highest));
}

#[test]
fn bytes_that_are_no_sketch_are_refused() {
    for bytes in [&[][..], &[2], &[1, 0], &[0, 0], &[0, 0, 0], &[0, 0, 54], &[0, 0x80, 0x20, 1], &[0, 0xFF, 0x1F, 1, 0, 1], &[0, 0x80]] {
        assert_eq!(Sketch::of_bytes(bytes), None, "{bytes:?}");
    }
    let mut full = vec![0xFFu8; 3_073];
    full[0] = 1;
    assert_eq!(Sketch::of_bytes(&full), None, "63 is higher than a run can be");
    let mut sketch = Sketch::default();
    assert!(!sketch.raise(Mark { register: 4_096, height: 1 }), "there is no such register");
}
