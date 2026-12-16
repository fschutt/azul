use super::*;

fn stream(bytes: &'static [u8]) -> impl FnMut(&mut [u8]) -> Result<(), String> {
    let mut at = 0;
    move |out: &mut [u8]| {
        for slot in out.iter_mut() {
            *slot = *bytes.get(at).ok_or("the stream is used up")?;
            at += 1;
        }
        Ok(())
    }
}

#[test]
fn alphabet_has_no_lookalikes() {
    assert_eq!(ALPHABET.len(), 31);
    for c in ['0', '1', 'i', 'l', 'o'] {
        assert!(!ALPHABET.contains(c), "{c}");
    }
}

#[test]
fn generate_follows_the_groups_and_the_bytes() {
    // bytes 0..9 are the first nine letters of the alphabet
    let mut fill = stream(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    assert_eq!(generate(&[3, 4, 3], &mut fill).unwrap(), "234-5678-9ab");
    let mut fill = stream(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    assert_eq!(generate(&[3, 3, 3], &mut fill).unwrap(), "234-567-89a");
}

#[test]
fn generate_skips_the_unfair_bytes() {
    // 248 and above are drawn again, 31 wraps to the first letter
    let mut fill = stream(&[255, 248, 31, 62, 0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(generate(&[3, 3], &mut fill).unwrap(), "222-345");
}

#[test]
fn generate_refuses_a_bad_shape() {
    let mut fill = stream(&[0; 64]);
    assert!(generate(&[], &mut fill).is_err());
    assert!(generate(&[3, 0, 3], &mut fill).is_err());
    assert!(generate(&[7, 7], &mut fill).unwrap_err().contains("at most 12"));
}

#[test]
fn generate_gives_up_on_a_source_of_unusable_bytes() {
    let mut fill = |out: &mut [u8]| {
        out.fill(255);
        Ok(())
    };
    assert!(generate(&[3, 4, 3], &mut fill).unwrap_err().contains("no usable bytes"));
    let mut broken = |_: &mut [u8]| Err("no source".to_string());
    assert_eq!(generate(&[3], &mut broken).unwrap_err(), "no source");
}

#[test]
fn generate_unique_draws_again_on_a_collision() {
    let mut fill = stream(&[0, 0, 0, 1, 1, 1]);
    let code = generate_unique(&[3], &mut fill, &|c| c == "222").unwrap();
    assert_eq!(code, "333");
    let mut fill = |out: &mut [u8]| {
        out.fill(0);
        Ok(())
    };
    assert!(generate_unique(&[3], &mut fill, &|_| true).unwrap_err().contains("taken"));
}

#[test]
fn normalize_reads_what_a_person_types() {
    let groups = [3, 4, 3];
    for typed in ["abc-defg-hjk", "ABC-DEFG-HJK", "abcdefghjk", "abc defg hjk", "  Abc-Defg-hJk\n", "a-b-c-d-e-f-g-h-j-k"] {
        assert_eq!(normalize(typed, &groups).as_deref(), Some("abc-defg-hjk"), "{typed:?}");
    }
    // a digit that is not in the alphabet, a letter that is not, a short and a long code, a number
    for typed in ["abc-defg-hj0", "abc-defg-hji", "abc-defg-hj", "abc-defg-hjkm", "12", "", "7", "abc-defg-hjl"] {
        assert_eq!(normalize(typed, &groups), None, "{typed:?}");
    }
}

#[test]
fn shape_names_the_groups() {
    assert_eq!(shape(&[3, 4, 3]), "xxx-xxxx-xxx");
    assert_eq!(shape(&[3, 3, 3]), "xxx-xxx-xxx");
}

#[test]
fn value_and_code_go_both_ways() {
    let groups = [3, 4, 3];
    assert_eq!(value_of("222-2222-222"), Some(0));
    assert_eq!(value_of("222-2222-223"), Some(1));
    assert_eq!(code_of(0, &groups).as_deref(), Some("222-2222-222"));
    assert_eq!(code_of(31, &groups).as_deref(), Some("222-2222-232"));
    for code in ["abc-defg-hjk", "zzz-zzzz-zzz", "xq4-8kdm-2nm"] {
        let value = value_of(code).unwrap();
        assert_eq!(code_of(value, &groups).as_deref(), Some(code));
    }
    let top = value_of("zzz-zzzz-zzz").unwrap();
    assert_eq!(top, 31u64.pow(10) - 1);
    assert_eq!(code_of(top + 1, &groups), None);
    assert_eq!(value_of("abc-0efg-hjk"), None);
    assert_eq!(value_of(""), None);
    assert_eq!(value_of(&"2".repeat(13)), None);
}
