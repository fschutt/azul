use super::*;
use crate::codegen::v2::bug_classes::ir;

#[test]
fn an_option_of_a_position_has_its_second_eightbyte_in_a_float_register() {
    assert_eq!(sse_eightbytes("OptionLogicalPosition", ir()), vec![false, true]);
    assert_eq!(sse_eightbytes("OptionLogicalSize", ir()), vec![false, true]);
}

#[test]
fn the_eightbyte_that_holds_the_tag_is_never_a_float_register() {
    assert_eq!(sse_eightbytes("OptionF32", ir()), vec![false]);
    assert_eq!(sse_eightbytes("OptionU32", ir()), vec![false]);
    assert_eq!(sse_eightbytes("OptionI32", ir()), vec![false]);
}

#[test]
fn a_union_larger_than_two_registers_has_no_float_eightbyte() {
    assert!(sse_eightbytes("OptionString", ir()).is_empty());
    assert!(sse_eightbytes("OptionPixelValue", ir()).is_empty());
}

#[test]
fn a_name_that_is_no_tagged_union_has_no_float_eightbyte() {
    assert!(sse_eightbytes("LogicalPosition", ir()).is_empty());
    assert!(sse_eightbytes("NoSuchType", ir()).is_empty());
}
