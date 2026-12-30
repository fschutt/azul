//! The size of a picture comes from the compositor; one that no buffer can hold is refused, not cut to a small buffer.

use super::buffer_size;

#[test]
fn a_picture_that_no_buffer_holds_is_refused() {
    assert_eq!(buffer_size(1920, 1080), Some((7680, 8_294_400)));
    // 4 * 0x4000_0001 is 4 in 32 bits: a buffer of four bytes a row, and a picture of a billion pixels a row written into it
    assert_eq!(buffer_size(0x4000_0001, 1), None);
    assert_eq!(buffer_size(65_536, 65_536), None);
    assert_eq!(buffer_size(u32::MAX, u32::MAX), None);
}
