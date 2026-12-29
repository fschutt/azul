use super::*;

#[test]
fn every_step_is_read_back_from_its_byte() {
    for byte in 0..=u8::MAX {
        assert_eq!(Step::of(byte).map(|step| step as u8), (1..=Step::OpenFiles as u8).contains(&byte).then_some(byte));
    }
}
