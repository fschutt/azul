use super::*;
use azlin_run_program::variables::NotSet;

#[test]
fn a_value_goes_in_as_it_is() {
    let mut given = Variables::none();
    for (name, value) in [("A_1", "it's $HOME"), ("B-C", "two\nlines \"$(id)\""), ("EMPTY", "")] {
        given.set(name, value).unwrap();
    }
    assert_eq!(read(&list(&given).unwrap()).unwrap(), given);
}

#[test]
fn a_file_that_is_no_list_starts_no_program() {
    for text in ["", "export A=1", "[[\"A\"]]", "[[\"A=B\",\"x\"]]", "[[\"\",\"x\"]]", "[[\"A\",\"x\\u0000y\"]]"] {
        assert!(read(text).is_err(), "{text:?}");
    }
    assert_eq!(Variables::none().set("A", "x\0y"), Err(NotSet::BadValue));
}

#[cfg(unix)]
#[test]
fn a_variable_that_is_no_text_is_an_error() {
    use std::os::unix::ffi::OsStrExt;
    let mut given = Variables::none();
    given.set("A", std::ffi::OsStr::from_bytes(&[0xff])).unwrap();
    assert!(list(&given).unwrap_err().contains("\"A\""));
}

#[test]
fn a_program_that_does_not_start_is_told() {
    let said = command(&["/there/is/no/list".to_string(), "/bin/true".to_string()]).unwrap_err();
    assert!(said.contains("list"), "{said}");
    assert!(command(&["only-a-list".to_string()]).unwrap_err().contains(WORD));
}
