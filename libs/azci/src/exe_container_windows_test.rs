use super::*;
use std::ptr;
use windows_sys::Win32::Security::DeriveCapabilitySidsFromName;

/// The number that Windows makes from the name of an ability.
fn number_of(name: &str) -> String {
    let (mut groups, mut groups_count, mut numbers, mut count) = (ptr::null_mut(), 0, ptr::null_mut(), 0);
    let name = wide(name);
    // SAFETY: the name ends with a zero, and Windows fills the four places. What it hands out stays until the test ends.
    unsafe {
        assert_ne!(DeriveCapabilitySidsFromName(name.as_ptr(), &raw mut groups, &raw mut groups_count, &raw mut numbers, &raw mut count), 0);
        assert_eq!(count, 1);
        text_of(*numbers).unwrap()
    }
}

#[test]
fn the_numbers_belong_to_the_names_beside_them() {
    assert_eq!(MAY, [number_of("registryRead"), number_of("azciNul")]);
    assert_eq!(DOTNET, [number_of("lpacCom"), number_of("lpacInstrumentation")]);
}

#[test]
fn a_program_gets_more_only_by_name() {
    assert_eq!(numbers_of(&abilities_word(&[])).unwrap(), MAY);
    assert_eq!(numbers_of(&abilities_word(&[Ability::DotNet])).unwrap(), [MAY, DOTNET].concat());
    assert!(numbers_of("everything").is_err());
}
