use super::num::Num;

#[test]
fn a_number_comes_back_from_the_saved_file_as_it_went_in() {
    for v in [96.99990749359132, 0.1 + 0.2, 1_234_567_890_123.456, 1e-9, -42.5, 0.0] {
        let num = Num::of(v);
        let text = serde_json::to_string(&num).expect("json");
        let back: Num = serde_json::from_str(&text).expect("number");
        assert_eq!(back, num, "{v} went through {text}");
    }
}

#[test]
fn a_number_is_kept_to_twelve_digits_so_that_a_sum_equals_its_round_figure() {
    assert_eq!(Num::of(0.1 + 0.2), Num::of(0.3));
    assert_ne!(Num::of(1.0), Num::of(1.0 + 1e-6));
}

#[test]
fn a_number_that_is_not_finite_is_refused_and_zero_stands_in_for_it() {
    assert!(Num::new(f64::NAN).is_none());
    assert!(Num::new(f64::INFINITY).is_none());
    assert_eq!(Num::of(f64::NEG_INFINITY), Num::of(0.0));
    assert!(serde_json::from_str::<Num>("1e999").is_err(), "a file cannot hold a number that is not finite");
}
