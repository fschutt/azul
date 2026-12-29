use azul_core::xml::{ComponentDefaultValue, ComponentFieldType};
use azul_css::props::basic::ColorU;

use super::{parse_default_value, parse_json_to_default_value};

/// Six bytes that are five letters: cutting them in pairs ended the program.
#[test]
fn a_colour_with_a_letter_of_two_bytes_is_refused() {
    let colour = ComponentFieldType::ColorU;
    for text in ["#aé123", "#12345é"] {
        assert!(parse_default_value(text, &colour).is_err(), "{text}");
        let json = serde_json::Value::from(text);
        assert!(
            parse_json_to_default_value(&colour, &json).is_err(),
            "{text}"
        );
    }

    let read = parse_default_value("#0c0d0e", &colour);
    assert_eq!(
        read,
        Ok(ComponentDefaultValue::ColorU(ColorU::new_rgb(
            0x0c, 0x0d, 0x0e
        )))
    );
}
