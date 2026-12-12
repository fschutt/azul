//! The ids a band gives its parts: a scenario finds the lines and the grid by them.

use super::*;

#[test]
fn the_lines_of_a_band_have_the_id_of_the_band_and_their_row() {
    assert_eq!(band_line_id("__azwriter_band", "context"), "__azwriter_band_context");
    assert_eq!(band_line_id("__azwriter_band", "thing"), "__azwriter_band_thing");
}
